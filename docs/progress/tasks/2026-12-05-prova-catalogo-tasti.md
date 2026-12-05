# Prova preliminare del catalogo e dei tasti (Fase 3, pezzo 2, Task 1)

Data: 2026-12-05. Spec: `docs/superpowers/specs/2026-12-05-phase3-catalog-keys-design.md`.
Piano: `docs/superpowers/plans/2026-12-05-phase3-catalog-keys.md`, Task 1 (cancello del piano).
Branch `feat/phase3-catalog-keys`, partito da `2a2f5b4`.

Nessun telefono vero era disponibile. Le risposte vengono dalla documentazione pubblica dei
produttori e, dove questa manca o non è raggiungibile, da template di provisioning pubblici e
mantenuti (FusionPBX, wazo-provd-plugins): in quel caso la risposta è marcata **[ASSUNZIONE]**
con la fonte. I fixture in `crates/yggdrasil-telephony/tests/fixtures/provisioning/` sono
**composti a mano**: il commento in testa a ogni file lo dice e cita la fonte.

## Deviazioni dalla spec e dal piano (da leggere per prime)

Ognuna ha la correzione proposta e il task che la applica nei «Vincoli per i task successivi»
in fondo (il numero fra parentesi è quello del vincolo).

1. **BLF: gli interni non hanno `hint` nel context interno.** Oggi `exten => N,hint,` per un
   interno esiste solo in `tenant-<slug>-sys_agent`, e solo se il tenant ha code; nessun
   endpoint lo raggiunge. La postazione (`tenant-<slug>-desk_N`) non include nulla e non arriva
   nemmeno all'hint dello slot. Il piano prevedeva solo `subscribe_context`: serve anche
   l'`hint` degli interni nel context interno (V1, Task 11).
2. **Il test BLF usa MongoDB.** `config_gen` non ha un generatore puro pubblico (`TenantData` e
   `load_tenant` sono privati): `blf_context.rs` genera la configurazione con
   `generate_config` su un Mongo di testcontainers, come `config_gen.rs`. Va eseguito sotto
   lucchetto (V1, Task 11).
3. **Catalogo §7.1 sbagliato in più righe** (V2, Task 2): Grandstream GRP2602 8 tasti (non 4),
   GRP2614 16 tasti (non 24) e **senza** GBX20, GRP2615 GBX20 fino a **4** moduli, GRP2616
   **senza** GBX20, GXP1628 10 tasti, GXP1630 11 tasti, GXP2135 **4** linee, GXP2160 48 tasti e
   **senza** modulo; Fanvil X210 96 tasti; Poly Edge E220 16/16, E350 32/32, E450 34/44,
   E550 34/48.
4. **Grandstream: codici di modalità diversi fra GRP e GXP**, e non solo i P-value: i P-value
   dei VPK sono **gli stessi** sulle due famiglie (V3, Task 7). La spec diceva il contrario.
5. **Grandstream: `P104` non è la suoneria del telefono** (è la suoneria dell'account, con
   valori 1-3 per suonerie personalizzate da caricare). Nessuna suoneria predefinita
   selezionabile per numero: `ringtone` si ignora per Grandstream (V3, Task 7 e Task 12 per
   il testo della pagina).
6. **Grandstream: `P238 = 2`** (salta il controllo del firmware) va scritto con `P194 = 1`,
   altrimenti il telefono cerca firmware su `fm.grandstream.com` a ogni controllo (V3, Task 7).
7. **Fanvil X-U: formato XML `sysConf`, non il testo `<<VOIP CONFIG FILE>>`** (Ruling 12
   capovolto) (V4, Task 8).
8. **Fanvil: il file comune esiste** (`F0V0X4U00000.cfg` e simili) (Ruling 13 capovolto) (V4,
   Task 2 e Task 8).
9. **Fanvil: fuso non scritto** (valori non documentati); valore BLF `NUMERO@LINEA/bc`, non
   `/b` (V4, Task 8).
10. **Poly: niente `device.*`**, chiamate rapide come **EFK** (non `speedDial`: su Edge E
    l'indice `SpeedDial` punta alla rubrica), formato dell'ora su due chiavi, suoneria
    `reg.N.ringType`, nessun `np.normal.ringing.calls.tonePattern`, master `<mac>.cfg` con il
    nome letterale (V5, Task 9).
11. **Gigaset**: `productID="e2"`, account per portatile con `SipAccount.0000N.*` e un
    `SipProvider.0.*` condiviso, trasporto 1/2/3 (UDP/TCP/TLS), fuso con nomi IANA, **nessuna
    lingua e nessun provisioning periodico** trovati, MAC maiuscolo confermato solo da un
    esempio (V6, Task 10).
12. **Snom: niente `fkey_label`**: l'etichetta è l'attributo `label` di `<fkey>`; `idx` parte da
    0; BLF come `blf sip:N@HOST` (V7, Task 6).
13. **Yealink W80B: `y000000000103.cfg`** solo per la regola «codice = prefisso del firmware»
    (**[ASSUNZIONE]**); W60B e W70B confermati (V8, Task 2 e Task 5).
14. **Grandstream: un tasto «linea» è possibile solo sui VPK fissi** (le prime 4-12 posizioni,
    secondo il modello). La spec ammette `line` su ogni posizione: serve un campo di catalogo
    `line_keys` e una regola di validazione in più (V3, Task 2, 3 e 12).
15. **Grandstream e Poly: `ringtone` parzialmente supportata** (Grandstream mai; Poly
    `ringer(N+1)`), **Fanvil e Gigaset senza fuso o lingua**: la regola §8.4 «nessun valore»
    copre i casi, ma la pagina deve dirlo (V3, V4, V6, Task 13).

## Esito in breve

| Domanda | Risposta | Verdetto |
|---|---|---|
| 1. Grandstream | Template ufficiali scaricati; P-value di account 1…N, provisioning, fuso, lingua, ora e VPK/MPK/EXT trovati. **P-value dei VPK uguali su GRP e GXP, codici di modalità diversi.** Nessuna suoneria numerata | **FUNZIONA CON CORREZIONI** |
| 2. Fanvil X-U | XML `sysConf` in `<mac>.cfg` (MAC minuscolo); file comune `F0V0<modello>00000.cfg`. Chiavi dai template FusionPBX | **[ASSUNZIONE]** sulle chiavi |
| 3. Poly | Master + `CONFIG_FILES`, `reg.*`, `prov.polling.*`, `lineKey.*`, `attendant.*`, EFK confermati dalla guida Edge E PVOS 8.5. VVX ed Edge E con gli stessi nomi | **FUNZIONA CON CORREZIONI** |
| 4. Gigaset | `provisioning.xml` poi `<MAC>.xml`; formato e parametri dal template wazo (N870, firmware 2.48) | **[ASSUNZIONE]**, ripiego per lingua e periodicità |
| 5. Yealink W | W60B 077, W70B 146 (guida Yealink), W80B 103 (regola del firmware); `handset.X.*` confermati per W70B | **FUNZIONA**, W80B **[ASSUNZIONE]** |
| 6. Tasti Yealink e Snom | Yealink: tipi 0/13/15/16, `local_time.time_format`; Snom: `label` (non `fkey_label`), idx da 0, D7 continua la numerazione, `time_24_format`, `user_ringer` | **FUNZIONA CON CORREZIONI** |
| 7. Catalogo | Tabella corretta sotto; User-Agent non documentati | **CORREZIONI** |
| 8. Fusi, lingue, suonerie | Tabella sotto | **FUNZIONA CON AVVERTENZE** |
| 9. BLF | Nessun endpoint arriva all'hint di un interno; la postazione nemmeno allo slot | **NO**: il Task 11 aggiunge hint e `subscribe_context` |

## 9. BLF — test

File: `crates/yggdrasil-telephony/tests/blf_context.rs`. Tenant `blf` con interno 101 (classe
`base`), 102 (senza classe), 103 (postazione, `hot_desk`), lotto `p` (numero 7160, slot 7161).
Il test legge il `context` di ogni endpoint in `pjsip.conf`, risale le righe `include =>` di
`extensions.conf` e raccoglie gli `exten => N,hint,` raggiungibili.

Prima esecuzione, con l'asserzione del piano (`endpoint_contexts_reach_the_hints`):

```
$ TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock \
    timeout -s KILL 900 cargo test -p yggdrasil-telephony --test blf_context -- --nocapture
running 1 test
blf-101: context tenant-blf-cos_base, hint raggiungibili {"7161"}
blf-102: context tenant-blf, hint raggiungibili {"7161"}
blf-103: context tenant-blf-desk_103, hint raggiungibili {}
context con hint: ["tenant-blf-sys_internal: {\"7161\"}"]
thread 'endpoint_contexts_reach_the_hints' panicked at crates/yggdrasil-telephony/tests/blf_context.rs:162:9:
blf-101 (context tenant-blf-cos_base) non arriva agli hint: {"7161"}
test result: FAILED. 0 passed; 1 failed
```

Causa nel codice: gli unici `hint` generati sono quelli degli slot
(`config_gen_services.rs`, `exten => {slot},hint,…` nel context interno) e quelli degli interni
in `agent_context` (`config_gen_apps.rs`, context `sys_agent`, scritto solo se il tenant ha
code). `extension_exten` non scrive hint. Il context della postazione (`desk_context`,
`config_gen.rs`) ha solo un ramo `_[+0-9a-zA-Z*#]!` con `Goto` e nessun `include`.

Il test committato fissa lo stato di oggi (`endpoint_contexts_do_not_reach_the_hints_today`) e
passa:

```
$ TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock \
    timeout -s KILL 900 cargo test -p yggdrasil-telephony --test blf_context -- --nocapture
running 1 test
blf-101: context tenant-blf-cos_base, hint raggiungibili {"7161"}
blf-102: context tenant-blf, hint raggiungibili {"7161"}
blf-103: context tenant-blf-desk_103, hint raggiungibili {}
test endpoint_contexts_do_not_reach_the_hints_today ... ok
test result: ok. 1 passed; 0 failed
```

## 1. Grandstream (GRP26xx, GRP260x, GXP16xx, GXP21xx)

### Fonti

- Template ufficiali: `https://www.grandstream.com/hubfs/Support%20Tools/config-template-12022026.zip`
  (linkato da <https://www.grandstream.com/support/tools>, sha256
  `5c6d5646…f49e`). File usati: `grp26xx_config_1.0.15.23.txt` (GRP2612-2616),
  `grp260x_config_1.0.7.74.txt` (GRP2602), `gxp2130_40_60_70_35_config_1.0.11.106.txt`
  (GXP2135/2160/2170), `gxp16xx_config_1.0.9.1.txt` (GXP1628/1630).
- «GS Provisioning Guide», <https://documentation.grandstream.com/wp-content/uploads/2021/11/GS_Provisioning_Guide.pdf>.
- «SIP Device Provisioning Guide», <https://documentation.grandstream.com/knowledge-base/sip-device-provisioning-guide/>.

### Nomi e ordine

GS Provisioning Guide: «it issues a request for a configuration file named "cfgMAC.bin" …
for example, "cfg000b820102ab.bin", the configuration file name should be in lower case»;
«For devices that support XML provisioning, they will also issue a request for an XML
configuration file "cfgMAC.xml"»; «If the download of cfgMAC.xml and cfgModelName (e.g.,
cfggrp2614.xml) files is not successful, the provision program will download the generic
cfg.xml file». Quindi: `cfg<mac>` (binario), `cfg<mac>.xml`, `cfg<modello>.xml`, `cfg.xml`,
**tutto minuscolo**. Il parametro `P8467` («Download and Process All Available Config Files. 0
- No, 1 - Yes. Default is No») conferma che di norma il telefono si ferma al primo file trovato:
il file comune serve solo quando manca `cfg<mac>.xml`. Il file con MAC deve quindi contenere
tutto (come già prevede la spec).

Struttura (GS Provisioning Guide): `<gs_provision version="1"><mac>000b82123456</mac><config
version="1"><P271>0</P271>…`; «The <mac> element is not mandatory … If it is present, the
provision program will validate the <mac> element with the actual MAC address».

**P-value o alias (spec §18): P-value.** Gli alias esistono per GRP26xx e GXP21xx
(`*_config_alias_*.xml`) ma non per GXP16xx; i P-value valgono per tutte le famiglie del
catalogo.

### Account 1…N

Stessi P-value su GRP26xx, GRP260x, GXP21xx e GXP16xx (estratti con uno script dai template;
GXP21xx: «Authenticate ID»/«Authenticate Password»):

| Campo | Acc. 1 | Acc. 2 | Acc. 3 | Acc. 4 | Acc. 5 | Acc. 6 |
|---|---|---|---|---|---|---|
| Attivo (0/1) | P271 | P401 | P501 | P601 | P1701 | P1801 |
| Nome account | P270 | P417 | P517 | P617 | P1717 | P1817 |
| Server SIP | P47 | P402 | P502 | P602 | P1702 | P1802 |
| Utente SIP | P35 | P404 | P504 | P604 | P1704 | P1804 |
| ID di autenticazione | P36 | P405 | P505 | P605 | P1705 | P1805 |
| Password | P34 | P406 | P506 | P606 | P1706 | P1806 |
| Nome visualizzato | P3 | P407 | P507 | P607 | P1707 | P1807 |
| Trasporto | P130 | P448 | P548 | P648 | P1748 | P1848 |

Trasporto: «SIP Transport. 0 - UDP, 1 - TCP, 2 - TLS/TCP. Default is 0». Il GRP260x (GRP2602)
usa gli stessi P-value per gli account 1-4 (gli account 5-6 del GRP260x sono P701/P801, ma il
GRP2602 ne ha 4). Il GRP26xx 1.0.15 arriva a 16 account (7-16: P50601…P51501 con lo stesso
schema, +100 per account) ma i VPK accettano solo gli account del modello (vedi catalogo).
`P47` con `host:porta` **[ASSUNZIONE]**: il template lo dichiara «String» senza formato.

### Provisioning

| P-value | Significato (template GRP26xx) | Valore |
|---|---|---|
| P212 | «Config Upgrade Via. 0 - TFTP, 1 - HTTP, 2 - HTTPS, 3 - FTP, 4 - FTPS» | 2 |
| P237 | «Config Server Path», predefinito `fm.grandstream.com/gs` (senza schema) | `<host>/_prov/<token>` |
| P194 | «Automatic Upgrade. 0 - No, 1 - Yes, check for upgrade every () minute» | 1 |
| P193 | «Automatic Upgrade Check Interval (m)… Number: 60-86400» | 60 |
| P238 | «Firmware Upgrade and Provisioning … 2 - Always skip the firmware check» | 2 (deviazione 6) |

`P237` senza `https://`: il protocollo lo dà `P212` (stesso formato del predefinito).

### Fuso, lingua, ora, suoneria

- **Fuso `P64`**: stringa POSIX dalla tabella del template («GMT+01:00 (Paris, Vienna, Warsaw,
  Roma, …) CET-1CEST-2,M3.5.0/02:00:00,M10.5.0/03:00:00»). Vedi la tabella della domanda 8.
- **Lingua `P1362`**: «en - English … it - Italiano … auto - Automatic».
- **Ora `P122`**: «Time Display Format. 0 - 12 Hour, 1 - 24 Hour».
- **Suoneria**: `P104` è «Account Ring Tone. -1 - No Ringtone, 0 - system ring tone, 1 - custom
  ring tone 1 … 5 - Default Ringtone»; `P8398` «Default Ring Tone» ha gli stessi valori;
  `P345` «System Ringtone» è una cadenza (`f1=440,f2=480,c=200/400;`). Non ci sono suonerie
  numerate incorporate: **Grandstream ignora `ringtone`** (deviazione 5).

### Tasti

**P-value dei VPK, uguali su GRP26xx, GRP260x e GXP21xx** (script sui blocchi «For <modello>»
dei tre template):

| VPK | Modo | Account | Descrizione | Valore |
|---|---|---|---|---|
| k = 1…6 | P(1363 + 2(k-1)) | P(1364 + 2(k-1)) | P(1465 + 2(k-1)) | P(1466 + 2(k-1)) |
| k = 7…48 | P(23800 + 4(k-7)) | P(23801 + 4(k-7)) | P(23802 + 4(k-7)) | P(23803 + 4(k-7)) |

(I VPK «fissi» hanno in più «Locked» P23968+k-1, che non scriviamo.) Account: «0 - Account 1,
1 - Account 2, …» (da 0). Nota del template: «Fixed VPKs can only be edited»; «Even if a
Dynamic VPK has mode set to None, it should be added in sequence. Skipping one will remove
everything after that VPK» — il generatore scrive tutte le posizioni, quindi va bene.

**Codici di modalità** (deviazione 4):

| Famiglia, tasto | Nessuna | Linea | BLF | Chiamata rapida |
|---|---|---|---|---|
| GRP26xx/GRP260x, ogni VPK | -1 | 31 (solo VPK fissi) | 1 | 0 |
| GXP21xx, VPK fissi («line VPK») | -1 | 0 («Default») | 11 | 10 |
| GXP21xx, VPK dinamici | -1 | — | 1 | 0 |
| GXP21xx, MPK fisici (GXP2160) e tasti EXT | -1 | — | 1 | 0 |
| GXP16xx, «Line Key» 1-3 | — | 0 | 11 | 10 |
| GXP16xx, MPK 1-8 | — (nessun valore «None») | — | 1 | 0 |

Citazioni: GRP «None (-1), SpeedDial (0), BLF (1) … Line (31)»; GXP fissi «-1 - None, 0 -
Default, 1 - shared line, 10 - Speed Dial, 11 - BLF»; GXP dinamici «-1 - None, 0 - Speed Dial, 1
- BLF»; GXP16xx Line Key «0 - Line, 1 - Shared Line, 10 - Speed Dial, 11 - BLF»; GXP16xx MPK «0 -
Speed dial ,1 - Busy Lamp Field … Number: 0 - 19». Un tasto «Linea» su un VPK dinamico non
esiste: il generatore deve scrivere `Line` solo dove il modo lo ammette e altrimenti saltare
il tasto con un avviso (vedi V3). Sul GXP16xx un MPK «vuoto» si scrive come chiamata rapida
con valore vuoto **[ASSUNZIONE]**.

**Altri tasti**:
- GXP2160: oltre ai 24 VPK ha 24 MPK fisici («MPK 1- GXP2130/2160 only», «MPK 9 - MPK 24 -
  GXP2160 only»): modo/account/nome/valore MPK 1-7 = P(323+k-1), P(301+3(k-1)),
  P(302+3(k-1)), P(303+3(k-1)); MPK 8-18 = P(353+4(k-8))…P(356+4(k-8)); MPK 19-24 =
  P(1440+4(k-19))…P(1443+4(k-19)). Numerazione lineare: posizioni 1-24 = VPK, 25-48 = MPK.
- GXP16xx: posizioni 1…L = «Line Key» (P1363/P1364/P1465/P1466 con passo 2), poi MPK 1-8
  (stessi P-value del GXP2160).

**Moduli di espansione** (deviazione 3): template GRP26xx «Extension Boards … FOR
GRP2615/GRP2624/GRP2670/GRP2650 only», 4 schede «EXT 1-4» da 40 tasti; template GXP21xx
«Extension Boards - GXP2140/GXP2170 only», 160 tasti. Modulo M, tasto K: modo
P(23000 + 200(M-1) + 5(K-1)), account +1, descrizione +2, valore +3 (verificato con uno script su
tutti i 160 tasti di entrambi i template). GBX20: FAQ Grandstream (risultato di ricerca su
<https://documentation.grandstream.com/knowledge-base/extension-modules-faq/>) «GBX20 is
compatible with GRP2615, GRP2624, GRP2650, GRP2670, GXV3350, and GXV3450», 40 tasti per
modulo, fino a 4 moduli. Nel catalogo: **solo GRP2615** con GBX20 (4 moduli), **solo GXP2170**
con GXP2200EXT (4 moduli).

### Fixture

- `grandstream-grp2614.xml`: `cfg000b82aa1611.xml`, interno 192, TCP, Roma, VPK gestiti;
- `grandstream-gxp2170.xml`: GXP2170 con modulo, codici GXP, estratto delle posizioni;
- `grandstream-common.xml`: `cfggrp2614.xml`, senza `<mac>` né account.

## 2. Fanvil X-U (X3U, X4U, X5U, X6U, X210)

### Fonti

- Fanvil, «Auto Provision Description» v1.1 (2018),
  <https://www.fanvil.com/Uploads/Temp/download/20191218/5df9dd9ce42f0.pdf>.
- Fanvil, «User Manual X3U&X4U&X5U&X6U» (2019), <https://fanvil.co.uk/downloads/pdf/fanvil-x4u-user-manual.pdf>.
- Fanvil, «DSS Key Configuration and Use Guide», <https://www.fanvil.com/Uploads/Temp/download/20191226/5e04227088ed7.pdf>.
- Template FusionPBX per X3U/X4U/X5U/X6U/X210 (`resources/templates/provision/fanvil/*/{$mac}.cfg`,
  commit `b57d57de` del 2026-03-18) e `app/fanvil/app_config.php`: non del produttore.

### Formato e nomi

- **Formato** (deviazione 7): l'Auto Provision Description: «Supported file formats include
  cfg, txt, and xml». Il testo `<<VOIP CONFIG FILE>>Version:2.0002` è documentato (2018), ma i
  template FusionPBX per gli X-U usano l'XML: «Template is optimized for firmware ver 2.2.10 and
  newer», radice `<sysConf><Version>2.0000000000</Version>…`, e Vodia indica per gli X4U il
  file `prov/fanvil-sysconf.xml` (<https://web.vodia.com/blog/fanvil-x4-x4u-provisioning>).
  Scelta: **XML `sysConf`** servito come `<mac>.cfg` (il nome non cambia).
- **MAC minuscolo**: «the MAC address of an X6 terminal is 00:15:65:11:3a:f8 and the
  configuration file name is 001565113af8.cfg».
- **File comune** (deviazione 8): tabella «Name of General Configuration File»: `X3U
  F0V0X3U00000.cfg`, `X4U F0V0X4U00000.cfg`, `X5U F0V0X5U00000.cfg`, `X6U F0V0X6U00000.cfg`,
  `X210 F0VX21000000.cfg`. Il manuale X-U: «Configuration File Name … If it is empty, phone
  will request the common file and device file which is named as its MAC address»;
  «Download Common Config enabled: Whether phone will download the common configuration
  file».
- **Aggiornamento**: il manuale: «Enable Server Digest: When the feature is enable, if the
  configuration of server is changed, phone will download and update»; «Update Interval … As
  default it is 1, means phone will check the update every 1 hour»; «Update Mode: 1. Disabled.
  2. Update after reboot. 3. Update after interval.»

### Chiavi ([ASSUNZIONE]: nomi dai template FusionPBX)

- Linea N: `<sip><line index="N">` con `PhoneNumber`, `DisplayName`, `RegisterAddr`,
  `RegisterPort`, `RegisterUser`, `RegisterPswd`, `EnableReg` (1), `Transport` (FusionPBX:
  0 UDP, 1 TCP, 3 TLS).
- Provisioning: `<ap>` con `DownloadCommonConf` (1), `FlashServerIP` (URL), `FlashFileName`,
  `FlashProtocol` (FusionPBX usa 5 con URL `https://`), `FlashMode` (FusionPBX 1),
  `FlashInterval` (ore).
- Lingua: `<phone><display><DefaultLanguage>` (`en`; `it` per analogia).
- Ora: `<phone><timeDisplay><TimeDisplayStyle>`; `app_config.php`: «1=12hr 0=24hr».
- Suoneria: `<line><RingType>` per linea; `app_config.php`: «Type 1»; il manuale: «Ring Type
  Type1-Type9».
- Fuso: `<phone><date><TimeZone>`, `TimeZoneName` («UTC-5 for US Eastern»), `DSTLocation`
  (indice di una tabella non pubblicata): **non scritto** (deviazione 9).
- Tasti DSS: `<dsskey><internal index="P"><Fkey index="K">` con `Type` (0 nessuna, 1 tasto
  memoria, 2 linea), `Value` e `Title`. Linea: `SIP<n>`. Memoria: `NUMERO@LINEA/SOTTOTIPO`,
  sottotipi da `app_config.php`: `bc` «blf_new» (BLF che chiama), `f` «speed_dial». Il BLF
  `…/b` della spec non compare. La linea nel valore parte da 1 **[ASSUNZIONE]**.
- Pagine per modello (FusionPBX «Each Internal Index contains N keys»): X4U e X5U 5 × 6 = 30,
  X6U 5 × 12 = 60, X210 3 × 32 = 96; X3U senza `internal`, solo `SidekeyConfig1 index="1…3"`.

### Fixture

`fanvil-x4u.cfg`: `0c383eaa1612.cfg`, interno 193, TCP, italiano, 24 ore, suoneria 2, pagina
1 dei tasti.

## 3. Poly VVX ed Edge E

### Fonti

- «Poly Edge E Series Phones Administrator Guide PVOS 8.5.0», <https://kaas.hpcloud.hp.com/pdf-public/pdf_14004826_en-US-1.pdf>.
- «UC Software Provisioning Guide» (agosto 2019), <https://h30434.www3.hp.com/psg/attachments/psg/Desk_IP_Conference_Phones/8840/1/UC%20Software%20Provisioning%20Guide_August_2019_3725-49128-001A.pdf>.
- «Administrator's Guide for the SoundPoint IP / SoundStation IP / VVX Family» (manualslib,
  pagine 256-257) per `tcpIpApp.sntp.*`.

### Master e ordine

- Provisioning Guide: «The default name for the master configuration file is
  00000000000.cfg»; «CONFIG_FILES — Enter the names of your configuration files in this
  attribute as a comma-separated list … The files names you enter to the CONFIG_FILES field
  write are read from left to right». La guida Edge E: «Create a primary configuration file
  000000000000.cfg for all the phones or a <MACAddress>.cfg for each phone, and add the generic
  profile configuration file to the CONFIG_FILES field».
- Ordine `<mac>.cfg` poi `000000000000.cfg`: non scritto nelle guide lette **[ASSUNZIONE]**
  (comportamento noto, riportato da più risultati di ricerca: «Phones look for a file named
  after their MAC address first and fall back to the master»). Il telefono chiede anche
  `<mac>-phone.cfg`, `<mac>-web.cfg` («Phone Menu: <MAC Address>-phone.cfg; Web Configuration
  Utility: <MAC Address>-web.cfg»), `<mac>-directory.xml`, `sip.ld` (APP_FILE_PATH, «the phone
  automatically searches for the sip.ld and <part number>.sip.ld files»): 404, non eventi.
- `[PHONE_MAC_ADDRESS]` in `CONFIG_FILES`: solo un utente del forum Polycom
  («"[PHONE_MAC_ADDRESS]reg.cfg"») **[ASSUNZIONE]**. Poiché il telefono chiede prima
  `<mac>.cfg`, il master per MAC scrive il nome **letterale** `<mac>-yggdrasil.cfg`; la variabile
  resta solo nel `000000000000.cfg`, che un telefono in inventario non usa (deviazione 10).

### Parametri (guida Edge E 8.5; nomi uguali sui VVX)

- Registrazione: `reg.x.address`, `reg.x.auth.userId`, `reg.x.auth.password`,
  `reg.x.displayName`, `reg.x.label`, `reg.x.server.y.address`, `reg.x.server.y.port`,
  `reg.x.server.y.transport` con «DNSnaptr (Default) … TCPpreferred … UDPOnly … TLS … TCPOnly».
- Polling: `prov.polling.enabled="1"`; `prov.polling.period` «The default is 86400. The integer
  value must be greater than 300 seconds»; `prov.polling.mode` «rel: Relative; the phone polls
  after the number of seconds specified by prov.polling.period». **«IMPORTANT: Configuring the
  following parameter(s) causes the phone to reboot.»** [ASSUNZIONE: solo quando il valore
  cambia; con valori costanti, un riavvio alla prima applicazione].
- `device.*`: ogni procedura richiede «Make sure your configuration file includes
  device.set="1"» e avvisa che il parametro «may cause the phone to reboot»; FusionPBX scrive
  `device.prov.serverName.set="1"` più `device.prov.serverName`. **Decisione: non scrivere
  `device.*`** (il telefono arriva già al server con DHCP 66/160 o configurazione manuale; un
  errore cambierebbe il server di provisioning in modo persistente).
- Tasti: «lineKey.reassignment.enabled="1"», «lineKey.x.category … Any (default), Unassigned,
  Line, BLF, EFK, SpeedDial, Presence», `lineKey.x.index`: Line → numero della linea; BLF →
  «Static BLF index number if up.staticBLF.FLKIndexRequired="1"»; SpeedDial → «The favorite
  index from someone in your directory»; EFK → «EFK index number if
  up.EFK.FLKIndexRequired="1"».
- BLF: `attendant.reg`, `attendant.resourceList.x.address`, `.label`, `.type` («normal … will
  place a call to the BLF when the phone is idle»). Fino a 50 risorse. FusionPBX scrive il solo
  numero in `address` **[ASSUNZIONE]**: il telefono lo completa con il dominio della
  registrazione.
- **Chiamate rapide come EFK** (deviazione 10): `SpeedDial` richiede la rubrica
  `<mac>-directory.xml`. EFK: `feature.enhancedFeatureKeys.enabled="1"`,
  `efk.efklist.x.mname` (deve iniziare con una lettera: «The <macro> string must begin with a
  letter»), `efk.efklist.x.status="1"`, `efk.efklist.x.label` [ASSUNZIONE sul nome],
  `efk.efklist.x.action.string="NUMERO$Tinvite$"` («$T<type>$ … invite dtmf refer intercom»).
  Etichette senza i caratteri riservati «! ' $ ^» («Macro names and macro labels cannot contain
  these special characters»).
- Ora: «lcl.datetime.time.24HourClock="1"» se la lingua è «English (Internal)
  (lcl.ml.lang="")», altrimenti «lcl.ml.lang.clock.x.24HourClock="1"» con x l'indice della
  lingua: si scrivono **entrambe**. Indici dal forum Poly: 10 `Italian_Italy`, 5
  `English_United_Kingdom` **[ASSUNZIONE]**.
- Lingua `lcl.ml.lang` = `Italian_Italy` | `English_United_Kingdom` **[ASSUNZIONE]** (valori
  dei VVX; la guida Edge E elenca le lingue senza i codici).
- Fuso (guida SoundPoint/VVX): `tcpIpApp.sntp.gmtOffset` «Offset of the local time zone from
  GMT, in seconds»; `tcpIpApp.sntp.daylightSavings.enable`, `.fixedDayEnable`,
  `.start.month`, `.start.dayOfWeek`, `.start.dayOfWeek.lastInMonth`, `.start.time`, e gli
  stessi `.stop.*`; predefiniti USA (inizio marzo, «date 8», fine novembre): per l'UE vanno
  scritti tutti (tabella della domanda 8).
- Suoneria: `reg.x.ringType="<ringtone name>"`; tabella «ringer1 Silent Ring, ringer2 Low
  Trill, … ringer6 High Trill». `np.normal.ringing.calls.tonePattern` della spec non compare.

### VVX ed Edge E

Stessi nomi dei parametri. Differenze: numero di registrazioni e di tasti (catalogo), modelli
software «EdgeE220/EdgeE350/EdgeE450/EdgeE550», pagine di tasti sugli Edge E (tabella «Line Key
Numbering»: E400 «1 to 8 Primary screen, page 1; 9 to 14 Secondary screen, page 1; 15 to 20
Secondary screen, page 2; 21 to 44 Primary screen, pages 2-4»; E500 «1 to 12 … 37 to 48»).
Con un modulo la numerazione cambia («Connecting the EM disables pagination»): coerente con
Ruling 15 (niente moduli Poly).

### Fixture

`poly-master.cfg` (variante `<mac>.cfg`), `poly-vvx450.cfg`, `poly-edge-e450.cfg`.

## 4. Gigaset N610, N670, N870

### Fonti

Il wiki Gigaset (`pro-wiki.gigaset.com`) non ha risposto durante la prova («No data for 30s»
su ogni pagina) e `teamwork.gigaset.com` richiede il login Microsoft. Fonti usate:
- estratti dei risultati di ricerca sulle pagine del wiki (citati sotto, non verificati sulla
  pagina intera);
- template N870 di wazo-provd-plugins (`plugins/wazo_gigaset/N870_83_v2_48_0/templates/base.tpl`
  e `common.py`, <https://github.com/wazo-platform/wazo-provd-plugins>), non del produttore.

### Risposte

- **Ordine**: «The N870 first tries a "provisioning.xml" file and falls back to the MAC-named
  file if that is absent» (estratto del wiki). Vodia: «The PBX expects an URL with the path
  83/1/provisioning.xml in the provisioning URL, which is the default for the N670 and N870»
  (<https://doc.vodia.com/docs/gigaset-provisioning>). `provisioning.xml`: 404, non evento.
- **MAC**: esempio del wiki (DHCP option 66): «a device with MAC 7C:2F:80:12:34:56 downloads
  HTTP://profile.gigaset.net/device/7C2F80123456.xml»: **maiuscolo** come nella spec.
  wazo scrive invece il file in minuscolo (`format_mac(..., uppercase=False)`) **[ASSUNZIONE:
  il server accetta entrambe le forme]**.
- **`productID`**: `e2` nel template wazo per l'N870 (firmware 2.48), con l'esempio del wiki
  «productID="e2"». N610 e N670 sono nella stessa famiglia del wiki («FAQ
  N870(E)N770N670N610N530») e nello stesso firmware «Nx70»: `e2` per tutti **[ASSUNZIONE]**.
- **Account**: `SipProvider.P.*` (`Name`, `Domain`, `ProxyServerAddress`, `ProxyServerPort`,
  `RegServerAddress`, `RegServerPort`, `TransportProtocol`) e per portatile
  `SipAccount.0000N.*` (`ProviderId`, `UserName`, `AuthName`, `AuthPassword`,
  `DisplayName`). Trasporto (`common.py`): «'udp': '1', 'tcp': '2', 'tls': '3'».
- **Assegnazione al portatile**: l'indice a cinque cifre di `SipAccount` è il portatile (wazo:
  `handset_no = line_no.zfill(5)`); un estratto (peoplefone) conferma che «Nx70 devices key
  per-handset parameters by handset IPUI rather than a line ID» solo in parte. wazo registra il
  portatile con `<oper value="0000N" name="add_hs">` e un codice `hs.0000N.DECT_AC`: noi **non**
  registriamo portatili (servirebbe un codice per portatile): ripiego della spec §8.3, i
  portatili si registrano dalla pagina web e ricevono l'account della loro posizione
  **[ASSUNZIONE]**. Mai `DeleteNotProvisionedHS`.
- **Provisioning periodico**: nessun parametro trovato **[ASSUNZIONE]**: solo
  `Provisioning.global.ProvisioningServer` (URL); la base rilegge all'avvio.
- **Fuso**: `DmGlobal.0.TimeZone` con nomi IANA (`common.py`, `_VALID_TZ_GIGASET` contiene
  `Europe/Rome`, `Europe/London`, `Greenwich`…, con ripiego per scarto).
- **Lingua**: nessun parametro trovato: **non scritta**.
- **Ruolo**: wazo: «By default, the N870 is set only as a base … It is necessary to set it to
  the All-in-one role»: da scrivere nella documentazione.
- **Linee**: nessun dato verificato; valori della spec (8/20/20) **[ASSUNZIONE]**.

### Fixture

`gigaset-n870.xml`: `7C2F80AA1616.xml`, portatile 1 = 196, portatile 2 = 192, TCP, Roma.

## 5. Yealink W-series

- **File comuni**: Yealink «Administrator's Guide for DECT IP Phones» (copia
  <https://sip-store.ru/modules/FilesInProduct/Files/Yealink%20W57R%20Administrator%20Guide.pdf>,
  «W70B IP DECT phones running firmware version 85 or later»): «The name of the common CFG file
  for W70B device is y000000000146.cfg». W60B: `y000000000077.cfg` (guida W60P su manualslib,
  stesso codice; template FusionPBX `yealink/w60b/y000000000077.cfg`). W80B: la tabella Yealink
  usata nel pezzo 1 non elenca le basi DECT; il firmware del W80B è `103.x.x.x.rom` («W80DM/W80B:
  103.x.x.x.rom», guida W80 su manualslib) e il codice del file comune è il prefisso del
  firmware (W70B 146 ↔ firmware 146.85.0.20; W60B 77): `y000000000103.cfg`
  **[ASSUNZIONE]**.
- **`handset.X.*`** (stessa guida, W70B): «handset.X.incoming_lines … It configures the lines to
  receive incoming calls for a specific handset … Multiple line IDs are separated by commas»,
  «handset.X.dial_out_lines», «handset.X.dial_out_default_line … Integer from 1 to 10»,
  «handset.X.name». Predefinito: «The incoming line for handset 2 is line 2». La guida li
  colloca in `<y0000000000xx>.cfg`; li scriviamo nel file con MAC **[ASSUNZIONE]**. W80B: stessi
  nomi **[ASSUNZIONE]** (non verificati sulla guida W80).
- Linee: W70B «The incoming line for DECT phone is line 1- line 10» → 10. W60B 8, W80B 100
  (datasheet W80: «up to 100 handsets, 100 SIP accounts» per il sistema; il limite della sola
  W80B con DM integrato non è documentato **[ASSUNZIONE]**).

Fixture: `yealink-w70b.cfg`.

## 6. Tasti Yealink e Snom (fissi)

### Yealink

- `linekey.X.type`, `linekey.X.line`, `linekey.X.value`, `linekey.X.label`: guida di
  amministrazione Yealink (copia manualshive, CP920, pagine 262-263: «Line … 0 or a line
  number», `value` «for example, a speed dial uses it for the number to dial»); tipi «15 =
  Line», «16 - BLF», «13 = Speed Dial», 0 nessuna (yay.com, 8x8, ringlogix: fonti di terzi).
- Moduli: `expansion_module.X.key.Y.type` ecc., «X is the expansion module number, and Y is the
  number of the key» (yay.com).
- Ora: `local_time.time_format` «0 (Hour 12) and 1 (Hour 24)» (guida T58A su manualslib, pagina
  72; appendice Brekeke).
- Suoneria: `phone_setting.ring_type = Ring[1-8]/Silent/Splash.wav` (yay.com) → `RingN.wav`
  **[ASSUNZIONE parziale]**.

### Snom

- `<fkey idx="n" context="identity" label="name" perm="">argument</fkey>` (manuale Snom D7 su
  manualslib, pagina 20); argomenti `line`, `speed 9175550240`, `dest sip:…`; il wiki Snom
  (`fkey`) elenca «line, dest, blf, speed, none». **L'etichetta è l'attributo `label`**:
  `fkey_label` non esiste (il wiki «Function keys» cita solo `gui_fkey_label` per i tasti
  contestuali). BLF: esempio pubblicato da Gigaset per Snom «blf sip:202@192.168.2.1;user=phone»
  → `blf sip:NUMERO@HOST` **[ASSUNZIONE parziale]**. Contenitore `<functionKeys>`
  **[ASSUNZIONE]**.
- **`idx` parte da 0** e il modulo continua dopo il telefono: manuale D7C «D785 … fkey idx
  0–23 … the first module's page 1 starts at 24–39»; «D735 … fkey idx 0–31 … first expansion
  module's page 1 as fkey idx 32–47». Posizione lineare p (da 1) → `idx = p - 1`; modulo M,
  tasto K → `idx = tasti_telefono + 48(M-1) + K - 1` **[ASSUNZIONE]** sulla continuità fra le
  pagine del modulo.
- `time_24_format`: «<time_24_format perm=…>VALIDVALUE</time_24_format>», valori «on, off»
  (Snom Service Hub).
- `user_ringer`: «<user_ringer idx="INDEX" …>», valori «Ringer1 … Ringer10, Silent, Custom»,
  predefinito «Ringer1».

Fixture: `yealink-t54w-keys.cfg`, `snom-d785-keys.xml` (solo le righe nuove).

## 7. Catalogo corretto

Fonti: template Grandstream (numero di blocchi «Account N … only» e scelte di «Account.» nei
VPK del modello; numero di VPK e MPK), FAQ GBX20, template FusionPBX Fanvil, guida Edge E
(«Supported Registrations», «Line Key Registration Assignments»), guida Yealink DECT, manuale
D7C. Yealink e Snom fissi: valori della spec, non riverificati salvo D785 (24) e D735 (32).

| Produttore | Modello | Tipo | Linee | Tasti | Espansione | File comune | Note |
|---|---|---|---|---|---|---|---|
| Grandstream | GRP2602 | fisso | 4 | **8** | — | `cfggrp2602.xml` | VPK 1-4 fissi, 5-8 dinamici |
| Grandstream | GRP2612 | fisso | 2 | 16 | — | `cfggrp2612.xml` | VPK «Account 0-1» |
| Grandstream | GRP2613 | fisso | 3 | 24 | — | `cfggrp2613.xml` | |
| Grandstream | GRP2614 | fisso | 4 | **16** | **—** | `cfggrp2614.xml` | |
| Grandstream | GRP2615 | fisso | 5 | 40 | GBX20, 40 tasti, **4** moduli | `cfggrp2615.xml` | |
| Grandstream | GRP2616 | fisso | 6 | 24 | **—** | `cfggrp2616.xml` | |
| Grandstream | GXP1628 | fisso | 2 | **10** | — | `cfggxp1628.xml` | 2 Line Key + 8 MPK [ASSUNZIONE: 2 Line Key] |
| Grandstream | GXP1630 | fisso | 3 | **11** | — | `cfggxp1630.xml` | 3 Line Key + 8 MPK |
| Grandstream | GXP2135 | fisso | **4** | 32 | — | `cfggxp2135.xml` | 8 VPK fissi |
| Grandstream | GXP2160 | fisso | 6 | **48** | **—** | `cfggxp2160.xml` | 24 VPK + 24 MPK |
| Grandstream | GXP2170 | fisso | 6 | 48 | GXP2200EXT, 40 tasti, 4 moduli | `cfggxp2170.xml` | 12 VPK fissi |
| Fanvil | X3U | fisso | 6 | 3 | — | **`F0V0X3U00000.cfg`** | `SidekeyConfig1` [ASSUNZIONE] |
| Fanvil | X4U | fisso | 12 | 30 | — | **`F0V0X4U00000.cfg`** | 5 pagine × 6 |
| Fanvil | X5U | fisso | 16 | 30 | — | **`F0V0X5U00000.cfg`** | 5 pagine × 6 |
| Fanvil | X6U | fisso | 20 | 60 | — | **`F0V0X6U00000.cfg`** | 5 pagine × 12 |
| Fanvil | X210 | fisso | 20 | **96** | — | **`F0VX21000000.cfg`** | 3 pagine × 32 |
| Poly | VVX150 | fisso | 2 | 2 | — | `000000000000.cfg` | valori della spec |
| Poly | VVX250 | fisso | 4 | 4 | — | `000000000000.cfg` | valori della spec |
| Poly | VVX350 | fisso | 6 | 6 | — | `000000000000.cfg` | valori della spec |
| Poly | VVX450 | fisso | 12 | 12 | — | `000000000000.cfg` | valori della spec |
| Poly | EdgeE220 | fisso | **16** | **16** | — | `000000000000.cfg` | 4 tasti × 4 pagine |
| Poly | EdgeE350 | fisso | **32** | **32** | — | `000000000000.cfg` | 8 × 4 |
| Poly | EdgeE450 | fisso | **34** | **44** | — | `000000000000.cfg` | 32 principale + 12 secondario |
| Poly | EdgeE550 | fisso | **34** | **48** | — | `000000000000.cfg` | 12 × 4 |
| Gigaset | N610 | base DECT | 8 | 0 | — | nessuno | [ASSUNZIONE] |
| Gigaset | N670 | base DECT | 20 | 0 | — | nessuno | [ASSUNZIONE] |
| Gigaset | N870 | base DECT | 20 | 0 | — | nessuno | limite della spec (Ruling 16) |
| Yealink | W60B | base DECT | 8 | 0 | — | `y000000000077.cfg` | |
| Yealink | W70B | base DECT | 10 | 0 | — | `y000000000146.cfg` | |
| Yealink | W80B | base DECT | 100 | 0 | — | `y000000000103.cfg` | [ASSUNZIONE] |

Le righe Yealink fisse e Snom restano quelle della spec §7.1.

**User-Agent dei produttori nuovi** (nessun produttore li documenta; deduzione tollerante come
nel pezzo 1):
- Gigaset: «"Gigaset N870 IP PRO/83.V2.11.0+build.a546b91;7C2F80E0D605"» (commento in
  `common.py` di wazo, da un dispositivo vero): cerca `Gigaset` e `N610`/`N670`/`N870`.
- Grandstream: `Grandstream Model HW GRP2614 SW 1.0.15.23 DevId 000b82aa1611`
  **[ASSUNZIONE]**: cerca `Grandstream` e un token del catalogo (`GRP2614`, `GXP2170`).
- Fanvil: `Fanvil X4U 2.x.x 0c383eaa1612` **[ASSUNZIONE]**: cerca `Fanvil` e il modello.
- Poly: `FileTransport PolycomVVX-VVX_450-UA/6.4.x` e `FileTransport
  PolyEdge-Edge_E450-UA/8.x` **[ASSUNZIONE]**: cerca `VVX_<n>` o `Edge_E<n>` e li mappa su
  `VVX<n>` / `EdgeE<n>`.

## 8. Fusi, lingue e suonerie

| | Europe/Rome | Europe/London | UTC |
|---|---|---|---|
| Grandstream `P64` | `CET-1CEST-2,M3.5.0/02:00:00,M10.5.0/03:00:00` | `GMT+0BST-1,M3.5.0/01:00:00,M10.5.0/02:00:00` | `TZN+0` (riga «GMT (Edinburgh, Casablanca, Monrovia)», senza ora legale) |
| Fanvil | non scritto | non scritto | non scritto |
| Poly `gmtOffset`, ora legale | 3600, enable 1, start 3/dom/ultimo/2, stop 10/dom/ultimo/3 | 0, enable 1, start 3/dom/ultimo/1, stop 10/dom/ultimo/2 | 0, enable 0 |
| Gigaset `DmGlobal.0.TimeZone` | `Europe/Rome` | `Europe/London` | `Greenwich` |

Altri fusi europei: Grandstream solo le righe della tabella del template (Parigi…Amsterdam →
stessa stringa CET; Helsinki/Atene/Tallinn → `EET-2EEST-3,M3.5.0/03:00:00,M10.5.0/04:00:00`;
Mosca `MSK-3`); fuori tabella, stringa POSIX costruita dallo scarto senza ora legale
**[ASSUNZIONE]**. Poly: scarto in secondi più ora legale UE per i fusi UE. Gigaset: il nome IANA
se è nell'elenco di `common.py`, altrimenti il ripiego per scarto di wazo.

| Lingua | Grandstream `P1362` | Fanvil `DefaultLanguage` | Poly `lcl.ml.lang` (indice) | Gigaset |
|---|---|---|---|---|
| `it` | `it` | `it` [ASSUNZIONE] | `Italian_Italy` (10) [ASSUNZIONE] | non scritta |
| `en` | `en` | `en` | `English_United_Kingdom` (5) [ASSUNZIONE] | non scritta |

| Suoneria | Yealink | Snom | Grandstream | Fanvil | Poly | DECT |
|---|---|---|---|---|---|---|
| `ringN` (1-5) | `RingN.wav` | `RingerN` | non scritta | `Type N` | `ringer(N+1)` (ringer1 è «Silent Ring») | ignorata |

Formato dell'ora `h24`/`h12`: Yealink `local_time.time_format` 1/0; Snom `time_24_format`
on/off; Grandstream `P122` 1/0; Fanvil `TimeDisplayStyle` 0/1 (invertito, [ASSUNZIONE]); Poly
`lcl.datetime.time.24HourClock` e `lcl.ml.lang.clock.<indice>.24HourClock` 1/0; Gigaset
nessuno.

## Vincoli per i task successivi

1. **BLF (Task 11).** Il test fallisce: il Task 11 (a) scrive `exten => N,hint,PJSIP/<slug>-N`
   per ogni interno (con la postazione occupata come in `agent_context`, se serve) nel context
   interno `tenant-<slug>-sys_internal`; (b) aggiunge `subscribe_context =
   tenant-<slug>-sys_internal` a **tutti** gli endpoint degli interni (per la postazione è
   indispensabile: il suo context non include nulla); (c) capovolge
   `endpoint_contexts_do_not_reach_the_hints_today` in `endpoint_contexts_reach_the_hints` (101
   e 7161 raggiungibili da `blf-101`, `blf-102`, `blf-103`, partendo da `subscribe_context`).
   Il test usa Mongo: va eseguito come gli altri test Mongo, sotto
   `flock target/tmp/testcontainers.lock`, e il comando del piano va corretto di conseguenza.
   Il piano (Task 11, «se il Task 1 l'ha chiesto») va letto come «sì».
2. **Catalogo (Task 2).** Usare la tabella della domanda 7. Fanvil ha `common_file`
   (`F0V0X3U00000.cfg`, `F0V0X4U00000.cfg`, `F0V0X5U00000.cfg`, `F0V0X6U00000.cfg`,
   `F0VX21000000.cfg`): `parse_file_name` li riconosce (senza distinzione di maiuscole) come
   comuni Fanvil. Il test `catalog_matches_task1_table` usa questi numeri. Campo nuovo
   `line_keys` (vincolo 3). Il Ruling 13 della spec va corretto per Fanvil. Gigaset:
   `provisioning.xml` → `None` (già nel piano). Poly: anche `<mac>-phone.cfg`,
   `<mac>-web.cfg`, `<mac>-directory.xml`, `sip.ld` → `None`.
3. **Grandstream (Task 7).** P-value dei VPK unici (tabella della domanda 1) per GRP e GXP;
   **codici di modalità per famiglia e per tipo di tasto** (tabella dei codici). Un tasto
   `Line` è ammesso solo sui VPK fissi (GRP2602, GRP2612, GRP2614: 1-4; GRP2615: 1-5;
   GRP2613, GRP2616, GXP2160: 1-6; GXP2135: 1-8; GXP2170: 1-12; GXP16xx: le Line Key 1…linee):
   il catalogo (Task 2) aggiunge a `ModelInfo` un campo `line_keys: u16` (posizioni che
   accettano `line`; per gli altri produttori = `keys`). Il generatore salta un `Line` fuori da
   quelle posizioni con un avviso (`tasto_orfano`, motivo «linea non ammessa in questa
   posizione») e la validazione al salvataggio (Task 3/12) lo rifiuta con 422. Moduli: P(23000 + 200(M-1) +
   5(K-1)). MPK del GXP2160 e del GXP16xx con i P-value della domanda 1. Scrivere `P238 = 2`
   con `P194 = 1`, `P193` in minuti (minimo 60). Nessuna suoneria: `ringtone` ignorata (il
   Task 12/13 mostra «non supportata» per Grandstream). Il test
   `grp_and_gxp_use_their_key_pvalues` del piano diventa `grp_and_gxp_use_their_mode_codes`.
4. **Fanvil (Task 8).** Generatore XML `<sysConf>` (Ruling 12 capovolto), servito come
   `<mac>.cfg` con `application/xml; charset=utf-8`; escape XML come gli altri produttori
   (non serve `fanvil_value`). Chiavi della domanda 2; tasti in `<internal index="P"><Fkey
   index="K">` con le pagine del modello (X3U: `SidekeyConfig1`); BLF `NUMERO@LINEA/bc`,
   chiamata rapida `NUMERO@LINEA/f`, linea `SIP<n>`, nessuna `Type 0`. Fuso non scritto.
   `common_file`: provisioning, lingua e ora, senza `<line>`. Il test
   `hostile_labels_fanvil` diventa «XML ben formato, nessun elemento iniettato».
5. **Poly (Task 9).** Nessun `device.*`. `<mac>.cfg` con `CONFIG_FILES="<mac>-yggdrasil.cfg"`
   letterale; `000000000000.cfg` con `[PHONE_MAC_ADDRESS]-yggdrasil.cfg`. Chiamate rapide e
   codici di servizio come EFK (`efk.efklist.K.*`, `lineKey.N.category="EFK"`,
   `up.EFK.FLKIndexRequired="1"`, `feature.enhancedFeatureKeys.enabled="1"`); BLF con
   `up.staticBLF.FLKIndexRequired="1"` e `lineKey.N.index` = indice della risorsa; posizioni
   vuote `Unassigned` senza `index`. Etichette EFK senza `! ' $ ^`. Ora su entrambe le chiavi;
   suoneria `reg.N.ringType`; fuso con `tcpIpApp.sntp.*` completo. Correggere la spec §8.3.
6. **Gigaset (Task 10).** `productID="e2"` per N610, N670 e N870; parametri della domanda 4;
   un `SipProvider.0` condiviso, `SipAccount.0000N.*` per la linea N; trasporto 1/2/3; fuso
   `DmGlobal.0.TimeZone`; nessuna lingua, nessun intervallo, nessun `oper`. Ripiego della spec
   §8.3 attivo per la registrazione dei portatili: la documentazione (Task 15) spiega la
   registrazione dalla pagina web e il ruolo «All-in-one». Il parser accetta il MAC in
   maiuscolo e minuscolo.
7. **Snom (Task 6).** `<fkey idx="p-1" context="active|<linea>" label="…" perm="R">` dentro
   `<functionKeys>`; `none` per le posizioni vuote; `blf sip:NUMERO@HOST`; nessun
   `fkey_label`; modulo M → `idx = keys + 48(M-1) + K - 1`. Correggere la spec §8.3.
8. **Yealink (Task 2 e Task 5).** Codici W confermati (077, 146; 103 [ASSUNZIONE]);
   `handset.X.*` nel file con MAC. `phone_setting.ring_type = RingN.wav`,
   `local_time.time_format`. Nessun cambio rispetto al piano.
9. **Documentazione (Task 15).** Elencare le [ASSUNZIONE] di questo documento fra i limiti
   da provare su hardware.
