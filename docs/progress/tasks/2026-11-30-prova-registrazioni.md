# Prova delle registrazioni (Fase 2, pezzo 6, Task 1)

Data: 2026-11-30. Spec: `docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`.
Piano: `docs/superpowers/plans/2026-11-30-phase2-recordings.md`, Task 1.

## Esito in breve

| Caso | Comportamento | Verdetto |
|---|---|---|
| 1 | Regola: `MixMonitor(<file>.wav,b)` dopo `Set(__YGG_REC=1)`; seconda regola | **FUNZIONA**: un solo file WAV mono 8 kHz 16 bit con le due parti, durata = tempo collegato (niente musica dello squillo) |
| 2 | Tasto: `automixmon => *1` con `X`/`x` di `Dial` e `Queue` | **FUNZIONA CON AVVERTENZA**: avvio, arresto, un file per tratto, bip a tutte e due le parti. `TOUCH_MIXMONITOR_PREFIX` non può contenere cartelle: i file vanno in `<astspooldir>/monitor/` |
| 3 | Tasto e regola sulla stessa chiamata | **FUNZIONA CON AVVERTENZA**: `automixmon` nativo ignora `YGG_REC` (ferma la regola). Serve `ygg_recdeny` di `applicationmap` sullo stesso `*1` più `X`/`x` tolte quando `YGG_REC=1`. Il bip d'errore (`beeperr`) lo sente solo chi preme |
| 4 | Scoperta dei file con gli hangup handler | **FUNZIONA**: regola = un passo con file, inizio e fine; tasto = un passo con il prefisso (linkedid), i tratti si trovano con `spool/monitor/<linkedid>-*` |
| 5 | Avviso | **FUNZIONA**: `Dial` `A(<chiamato>:<chiamante>)` (separatore `:`, non `^`); `Playback` prima del collegamento in entrata e prima di `Queue`; `beep` senza audio |
| 6 | Trasferimenti cieco e assistito | **FUNZIONA**: la registrazione resta sul canale su cui è attaccata, un solo file e un solo passo, stesso `linkedid` |
| 7 | Conferenza: `POST /bridges/{id}/record` | **FUNZIONA CON AVVERTENZA**: file in `spool/recording/<nome>.wav` (fuori non si scrive), fine da sola all'uscita dell'ultimo; la registrazione **sopravvive** alla riconnessione ARI |
| 8 | Permessi con Asterisk non root | **FUNZIONA**: file `0644` e cartelle `0755` di `yggdrasil`; `yggdrasil` legge, sposta e cancella |

Nessun caso è fallito e nessuna riserva della spec è servita. Il caso 7 cambia un punto del
design: dopo una riconnessione ARI la registrazione della sala non riparte in un file nuovo, perché
quella in corso è ancora viva. Lo scostamento è scritto nella spec, sezione «Scostamenti decisi in
esecuzione», insieme allo spostamento dei file del tasto e delle sale. I Task 3 e 5 possono
partire con le righe della sezione «Righe che hanno funzionato».
Verifiche: 72 PASS, 0 FAIL (ultima esecuzione completa di `run.sh`).

## Ambiente

- Asterisk 22.11.0 del tarball `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`, estratto
  in un container Debian 12 (`DEBIAN_IMAGE` di `asterisk-build/versions.env`) senza rete.
  Configurazione minima come `asterisk_config.rs` (directory, `autoload = yes`, `http.conf`,
  `ari.conf` con `channelvars = CHANNEL(linkedid)`, `musiconhold.conf`) più `pjsip.conf`,
  `extensions.conf`, `features.conf` e `queues.conf` della prova.
- **Asterisk gira come utente `yggdrasil`** (`runuser -u yggdrasil`, umask `0022` come systemd),
  come lo avvia il supervisore. Il wrapper del tarball esegue `asterisk.bin` attraverso il loader:
  nel processo `comm` vale `ld-linux-x86-64`, il nome si legge solo da `cmdline`.
- Tre telefoni senza autenticazione, con contatto statico, `language = it` e
  `dtmf_mode = rfc4733`: A = 100 (porta 5071), B = 200 (5072), C = 300 (5073). Ognuno manda un
  tono diverso: A 440 Hz, B 1000 Hz, C 1700 Hz. La prova riconosce così dal WAV chi si sente,
  secondo per secondo (filtro di Goertzel: `AB` = si sentono A e B).
- Una coda `acme-1-q` (`ringall`, musica `default`) con il solo membro `PJSIP/200`.
- Cartelle: le regole scrivono in `/var/ast/recordings/acme-1/<AAAA>/<MM>/<GG>/` (UTC), il tasto
  in `/var/ast/spool/monitor/`, le sale in `/var/ast/spool/recording/acme-1/<AAAA>/<MM>/<GG>/`.
- Riproduzione: `packaging/test/sipp/spike-recordings/run.sh [rule key keyrule announce transfer
  conference perms]`. Ogni prova verifica i fatti chiave con una riga `PASS` o `FAIL`; `run.sh`
  esce con codice 1 se c'è almeno un `FAIL` o un'eccezione. Il `docker build` dell'immagine
  `yggdrasil-spike-recordings:latest` usa la cache delle prove dei pezzi 4 e 5 (stesso
  `Dockerfile`). La prova gira con `--network none` e il container ha `--rm`.
- Gli esiti completi finiscono in `packaging/test/sipp/spike-recordings/out/`, ignorata da git:
  - `spike.log`;
  - `events.jsonl` con ogni evento ARI (`subscribeAll=true`, per avere i `ChannelUserevent`);
  - `asterisk-full.log` con il traffico SIP, il dialplan eseguito e i prompt riprodotti;
  - `recordings-tree.txt` con proprietario, permessi e dimensione dei file rimasti.

**Scostamento dal piano: i telefoni non sono scenari SIPp**, come nei pezzi 4 e 5. Servono un
flusso RTP continuo con un tono riconoscibile, i DTMF RFC 4733 su quello stesso flusso, la
risposta ritardata alle chiamate di Asterisk e i `REFER` (cieco e con `Replaces`). `spike.py` è un
UA SIP minimo in Python, solo libreria standard più `python3-websocket` per gli eventi ARI.

## 1. Regola: `MixMonitor` con `b` — FUNZIONA

Estensione 601: due regole di fila (`inbound_route`, poi `extension`), poi `Dial(PJSIP/200,,m)`.
B risponde dopo 3 s, A riaggancia dopo 4 s di conversazione.

- Un solo file: `recordings/acme-1/2026/11/30/1796041912.0-1796041912-r.wav`. Il nome è
  `<linkedid>-<epoch>-r.wav` e non contiene numeri di telefono.
- La seconda regola trova `YGG_REC=1` e non avvia nulla: un solo `recording_start` e un
  `recording_skip` con `origin: extension`.
- Formato: `channels 1, rate 8000, width 2` (WAV mono 8 kHz 16 bit). Intestazione coerente con
  la dimensione: il file è chiuso al riaggancio.
- **Niente musica dello squillo:** A ha sentito la musica (`Started music on hold, class
  'default'`), eppure il file dura 4,0 s, quanto la conversazione, mentre la chiamata è durata
  7,0 s.
- Le due parti ci sono: `['AB', 'AB', 'AB', 'AB']`.
- `MixMonitor` crea da sé le cartelle `AAAA/MM/GG` che mancano.

## 2. Tasto: `automixmon` — FUNZIONA CON AVVERTENZA

Estensione 610 con `Dial(PJSIP/200,,Xx)` e 611 con `Queue(acme-1-q,Xx)`.

- Il primo `*1` di A avvia, il secondo ferma: il primo tratto ha l'intestazione coerente a metà
  chiamata (3,94 s) e non cresce più. Il terzo `*1` apre un secondo file, il quarto lo chiude.
  In coda (`Queue` con `X`) succede lo stesso.
- **Bip:** `TOUCH_MIXMONITOR_MESSAGE_START=beep` e `TOUCH_MIXMONITOR_MESSAGE_STOP=beep` suonano
  a tutte e due le parti a ogni avvio e arresto (6 `beep` su A e 6 su B per tre avvii e tre
  arresti). `TOUCH_MIXMONITOR_BEEP` non serve: è il bip periodico.
- **Dove finisce il file (avvertenza).** Il nome è
  `<TOUCH_MIXMONITOR_PREFIX>-<epoch>-<TOUCH_MIXMONITOR>.<TOUCH_MIXMONITOR_FORMAT>`, sempre
  relativo alla cartella `<astspooldir>/monitor/`:
  - `automixmon` sostituisce ogni `/` con `-`. La prima prova, con il prefisso
    `/var/ast/recordings/acme-1/2026/11/30/<linkedid>`, ha dato il nome
    `-var-ast-recordings-acme-1-2026-11-30-1796041122.0-`;
  - il nome è troncato a `strlen(TOUCH_MIXMONITOR) + 49` caratteri: con il suffisso `od`
    restano 33 caratteri per il prefisso.
  Con prefisso `${CHANNEL(linkedid)}` e suffisso `od` i nomi sono come
  `spool/monitor/1796041921.2-1796041923-od.wav`.
- **Su quale canale.** Chi preme registra il canale dell'altra parte (`Begin MixMonitor Recording
  PJSIP/200` quando preme A). Se anche l'altra parte ha il tasto (`x`), il suo `*1` non ferma il
  tratto di A: ne avvia uno suo sul canale di A
  (`spool/monitor/1796041921.2-1796041940-od.wav`). Il Task 3 dà quindi `X` o `x` solo al lato
  dell'interno autorizzato.
- Le due parti si sentono in ogni tratto (`AB`).
- **Limite non provato.** Il nome ha l'epoch in secondi: due tratti avviati nello stesso secondo
  avrebbero lo stesso nome.

## 3. Tasto e regola sulla stessa chiamata — FUNZIONA CON AVVERTENZA

- **620, regola più `automixmon` nativo (`Dial` con `Xx`), senza la funzione d'errore.**
  `automixmon` ignora `YGG_REC`. Il `*1` di A ha aperto un secondo file sul canale di B mentre la
  regola registrava A. Il `*1` di B ha fermato la regola (`AutoMixMonitor used to stop recording
  call` / `End MixMonitor Recording PJSIP/100`): il file della regola smette di crescere. Il
  tasto nativo da solo non rispetta la spec.
- **621, regola più `Xx` più `ygg_recdeny` sullo stesso `*1`.** Vince la funzione di
  `applicationmap`: `beeperr` ad A e a B, nessun file nuovo, la regola continua.
- **622, regola con `X`/`x` tolte quando `YGG_REC=1`, più `ygg_recdeny` (scelta per il Task 3).**
  `*1` di A e di B: nessun file nuovo, la regola cresce, `beeperr` suona solo a chi preme (due
  riproduzioni in tutto). Nel file della regola il bip non si sente e le due parti restano
  (`AB` per 9 s).
- **610 → 623, tratto a richiesta attivo e poi una regola.** A preme `*1` (tratto sul canale di
  B), poi trasferisce B alla cieca verso 623. Lì la regola esegue `StopMixMonitor()` sul canale
  di B:
  - il tratto a richiesta si chiude (2,28 s, intestazione coerente, non cresce più);
  - la regola apre il suo file, che registra B e C per 13,86 s;
  - dopo, il `*1` di B e quello di C danno `beeperr` e non avviano nulla.
  Tutti e tre i canali hanno `linkedid` `1796041990.12`.
- Il bip d'errore lo sente solo chi preme. La spec chiede «l'utente sente un bip d'errore»: va
  bene così.

## 4. Scoperta dei file — FUNZIONA

- **Regola.** L'hangup handler `ygg-rec-hh`, messo con `CHANNEL(hangup_handler_push)` sul canale
  che porta la registrazione, emette al riaggancio:
  `{"kind": "recording", "origin": "inbound_route", "file":
  "/var/ast/recordings/acme-1/2026/11/30/1796041912.0-1796041912-r.wav", "start":
  "1796041912", "end": "1796041919"}`.
  `start` è l'istante della regola, quindi comprende lo squillo (7 s contro i 4 s del file). La
  durata vera va letta dall'intestazione del WAV (`frames / rate`).
- **Tasto.** `automixmon` non dice nulla al dialplan a ogni tratto. `TOUCH_MIXMONITOR_OUTPUT`
  contiene solo l'ultimo nome. L'hangup handler `ygg-od-hh` emette il prefisso:
  `{"kind": "recording_ondemand", "prefix": "1796041921.2", "last":
  "1796041921.2-1796041940-od.wav", "end": "1796041946"}`.
  `spool/monitor/<prefisso>-*` trova esattamente i tre tratti della chiamata, compresi quelli
  chiusi a metà chiamata. A chiamata conclusa tutti hanno l'intestazione coerente. Per ogni
  tratto:
  - l'inizio è l'epoch nel nome;
  - la fine è `mtime`;
  - la durata si legge dall'intestazione.
- Nessun evento ARI per `MixMonitor`. I tipi visti con `subscribeAll` sono `BridgeCreated`,
  `BridgeDestroyed`, `ChannelConnectedLine`, `ChannelCreated`, `ChannelDestroyed`,
  `ChannelDialplan`, `ChannelDtmfReceived`, `ChannelEnteredBridge`, `ChannelHangupRequest`,
  `ChannelLeftBridge`, `ChannelStateChange`, `ChannelUserevent`, `ChannelVarset`,
  `DeviceStateChanged` e `Dial`.

## 5. Avviso — FUNZIONA

- **650, regola sul chiamante, `Dial(PJSIP/200,,A(conf-now-recording:beep))`.** B sente
  `conf-now-recording`, A il `beep`. Il separatore è `:`; con `^` Asterisk cerca un file
  `conf-now-recording^beep` che non esiste e salta l'avviso (`error streaming file`).
  - Con `A()` il chiamante riceve il `200 OK` solo dopo l'avviso.
  - Il file dura 5,02 s, quanto A è stato collegato. B aveva risposto 2,6 s prima: l'avviso non
    entra nel file.
- **654, rotta in uscita con la registrazione sul chiamato,
  `Dial(PJSIP/200,,A(conf-now-recording:beep)U(ygg-rec-callee^outbound_route))`.** Stesso
  risultato: avviso a B, bip ad A, un file da 5,0 s senza l'avviso. L'epoch nel nome è quello
  della risposta di B, perché `U()` gira dopo la risposta.
- **651, rotta in entrata.** `Answer()` e `Playback(conf-now-recording)` prima della regola e di
  `Dial`: A sente l'avviso, il file (3,0 s) comincia al collegamento.
- **652, coda.** Lo stesso prima di `Queue`.
- **653, senza audio scelto.** `Playback(beep)` al posto dell'avviso.

## 6. Trasferimenti — FUNZIONA

La registrazione resta sul canale su cui `MixMonitor` è attaccato e lo segue nel bridge nuovo.

| Caso | Chi trasferisce | File | Toni per secondo | Passi `recording` |
|---|---|---|---|---|
| 660 cieco (regola su A, chiamante) | B | 1 | `AB AB AC AC AC AC` | 1 |
| 660 assistito (regola su A) | B, consultando C | 1 | `AB AB AB ABC AC AC AC` | 1 |
| 661 cieco (regola su B, chiamato, con `U()`) | A | 1 | `AB AB BC BC BC BC` | 1 |
| 661 assistito (regola su B) | A, consultando C | 1 | `AB AB AB ABC BC BC BC` | 1 |
| 660, esce il canale registrato | A | 1 | `AB AB` (finisce con A) | 1 |

- Nel cieco i tre canali hanno lo stesso `linkedid` (per esempio `1796042044.25`).
- Nell'assistito i canali della consultazione nascono con un `linkedid` loro (`1796042054.30`
  contro `1796042052.28`). Il collettore li unisce già alla chiamata originale (pezzo 3).
- Il file e il passo portano il `linkedid` della chiamata originale, quello del canale
  registrato.
- Il secondo `ABC` dell'assistito è l'istante del `REFER`, quando i tre audio si sovrappongono.
- Quando esce il canale che porta la registrazione, il tratto finisce. B e C continuano senza
  registrazione, come dice il §11.2.

## 7. Conferenza: `POST /bridges/{id}/record` — FUNZIONA CON AVVERTENZA

Bridge `mixing,dtmf_events` creato dall'app, partecipanti B e C da `Stasis(spike,conf)`. Ognuno
riceve `conf-now-recording` sul proprio canale.

- `POST /bridges/ygg-conf-acme-1/record?name=acme-1/2026/11/30/conf-1-…&format=wav&ifExists=fail`
  risponde `201`; poi arriva `RecordingStarted`. Il file è
  `spool/recording/acme-1/2026/11/30/conf-1-1796042088.wav`, con le cartelle create da Asterisk:
  WAV mono 8 kHz 16 bit, B e C presenti.
- **Fuori da `spool/recording` non si scrive.** Il nome `/var/ast/recordings/x` è accettato, ma
  perde la `/` iniziale e il file diventa `spool/recording/var/ast/recordings/x.wav`. Un nome con
  `..` risponde `500 Error parsing request`.
- **Fine all'uscita dell'ultimo.**
  - Con un partecipante ancora dentro la registrazione continua (`live` → `200`, `state:
    recording`).
  - All'uscita dell'ultimo finisce da sola: `RecordingFinished` con `duration: 7`. Il bridge
    resta, vuoto.
  - Una registrazione avviata su un bridge vuoto finisce da sola dopo circa 4 s, con
    `duration: 0`: va avviata dopo l'ingresso del primo partecipante.
- **Sala riaperta.** Nello stesso bridge una registrazione nuova, con un nome nuovo, è un file
  nuovo, chiuso all'uscita dell'unico partecipante.
- **Riconnessione ARI (avvertenza, cambia il §4).**
  - Con il WebSocket chiuso per 3 s la registrazione resta viva: `live` → `200` con `state:
    recording`, prima e dopo la riconnessione.
  - Fermarla e ripartire con un nome nuovo funziona (`201`), ma spezza la sala in due file senza
    motivo.
  - Se l'ultimo esce a WebSocket chiuso, `RecordingFinished` va perso. Dopo la riconnessione
    `live` → `404` e `GET /recordings/stored/{nome}` → `200`.
  - Scostamento 1 della spec.
- Con `subscribeAll=true` ogni evento di registrazione arriva due volte, una per l'iscrizione al
  bridge dell'app e una per `subscribeAll`. L'applicazione dei servizi non usa `subscribeAll`.

## 8. Permessi con Asterisk non root — FUNZIONA

- Asterisk gira come `yggdrasil` (uid 999).
- `MixMonitor`, `automixmon` e le registrazioni ARI creano file `0644` e cartelle `0755`, tutti di
  `yggdrasil:yggdrasil` (umask `0022`).
- `yggdrasil` legge un file, lo cancella, sposta con `mv` un file di sala da `spool/recording` a
  `recordings/acme-1/AAAA/MM/GG/` e cancella l'intera cartella del tenant.
- Nella prova anche `nobody` legge un file, perché qui le cartelle superiori sono `0755`. Nel
  prodotto `asterisk-var` è `0700` (`asterisk_config.rs`) e nessun altro utente ci entra. Il
  supervisore deve creare `asterisk-var/recordings` e `asterisk-var/spool/monitor` come le altre
  cartelle di lavoro: Asterisk crea `spool/monitor` da sé, ma con `0755`.

## Righe che hanno funzionato (per i Task 3 e 5)

### `features.conf`

```
[general]
recordingfailsound = beeperr

[featuremap]
automixmon => *1

[applicationmap]
ygg_recdeny => *1,self,Playback,beeperr
```

### Regola (dialplan)

```
[ygg-rec-start]
exten => s,1,GotoIf($["${YGG_REC}"="1"]?already)
 same => n,StopMixMonitor()
 same => n,Set(__YGG_REC=1)
 same => n,Set(__DYNAMIC_FEATURES=ygg_recdeny)
 same => n,Set(YGG_REC_START=${EPOCH})
 same => n,MixMonitor(${RECDIR}/${STRFTIME(${YGG_REC_START},UTC,%Y/%m/%d)}/${CHANNEL(linkedid)}-${YGG_REC_START}-r.wav,bi(YGG_REC_ID))
 same => n,Set(YGG_REC_FILE=${MIXMONITOR_FILENAME})
 same => n,Set(CHANNEL(hangup_handler_push)=ygg-rec-hh,s,1(${ARG1}))
 same => n,UserEvent(YggStep,kind: recording_start,origin: ${ARG1},file: ${YGG_REC_FILE},start: ${YGG_REC_START})
 same => n,Return()
 same => n(already),UserEvent(YggStep,kind: recording_skip,origin: ${ARG1})
 same => n,Return()

[ygg-rec-hh]
exten => s,1,UserEvent(YggStep,kind: recording,origin: ${ARG1},file: ${YGG_REC_FILE},start: ${YGG_REC_START},end: ${EPOCH})
 same => n,Return()
```

- Rotta in entrata, coda, interno: `Gosub(ygg-rec-start,s,1(<origine>))` sul canale del
  chiamante, prima di `Dial` o `Queue`.
- Rotta in uscita, con la registrazione sul chiamato:
  `Set(__YGG_REC=1)` più `Dial(...,A(<avviso>:beep)U(ygg-rec-callee^outbound_route))`.
  `ygg-rec-callee` è `ygg-rec-start` senza il controllo di `YGG_REC` e senza `StopMixMonitor`.
  Nella prova il controllo «una sola registrazione» e `DYNAMIC_FEATURES` per questo caso li fa il
  generatore prima di `Dial`.
- Avviso: `Answer()` più `Playback(<avviso>)` (o `Playback(beep)`) prima della regola, in entrata
  e in coda; `A(<avviso>:beep)` di `Dial` verso il chiamato.

### Tasto (dialplan)

```
[ygg-od-setup]
exten => s,1,Set(__TOUCH_MIXMONITOR_PREFIX=${CHANNEL(linkedid)})
 same => n,Set(__TOUCH_MIXMONITOR=od)
 same => n,Set(__TOUCH_MIXMONITOR_FORMAT=wav)
 same => n,Set(__TOUCH_MIXMONITOR_MESSAGE_START=beep)
 same => n,Set(__TOUCH_MIXMONITOR_MESSAGE_STOP=beep)
 same => n,Set(CHANNEL(hangup_handler_push)=ygg-od-hh,s,1)
 same => n,Return()

[ygg-od-hh]
exten => s,1,UserEvent(YggStep,kind: recording_ondemand,prefix: ${TOUCH_MIXMONITOR_PREFIX},last: ${TOUCH_MIXMONITOR_OUTPUT},end: ${EPOCH})
 same => n,Return()
```

- `Dial(...,${IF($["${YGG_REC}"="1"]?:X)})` se l'interno autorizzato chiama, `x` se è chiamato;
  per le code `Queue(<coda>,X)` o `x` allo stesso modo.
- Nella prova l'hangup handler sta sul canale del chiamante. Un chiamante che esce prima (per
  esempio dopo un trasferimento) emette il passo prima della fine della chiamata. Per questo
  `yggdrasil` cerca i tratti in `spool/monitor/<linkedid>-*` alla chiusura della chiamata nel
  collettore, non all'arrivo del passo.

### Conferenza (ARI)

1. Dopo l'ingresso del primo partecipante:
   `POST /bridges/{id}/record?name=<tenant>/<AAAA>/<MM>/<GG>/<nome>&format=wav&ifExists=fail` →
   `201`.
2. A ogni ingresso: `POST /channels/{id}/play?media=sound:conf-now-recording` (o l'audio della
   sala) sul canale che entra.
3. Fine: `RecordingFinished` all'uscita dell'ultimo, senza chiamate. Il file è
   `<astspooldir>/recording/<nome>.wav`; `yggdrasil` lo sposta con `rename` in
   `recordings/<tenant>/…`.
4. Riconciliazione: `GET /recordings/live/{nome}` (`200`: continua) e
   `GET /recordings/stored/{nome}` (`200`: finita mentre l'app era scollegata). Il nome va
   codificato per intero nell'URL (`/` → `%2F`).

## Vincoli per i Task successivi

1. **Task 3.** `X`/`x` solo quando `YGG_REC` non vale `1`, più `ygg_recdeny` acceso dalla regola:
   con `automixmon` nativo un `*1` può fermare la registrazione di regola (caso 620).
2. **Task 3.** `X` o `x` solo al lato dell'interno autorizzato: dati a tutti e due, ogni lato
   registra il canale dell'altro in tratti indipendenti.
3. **Task 3.** `A(<chiamato>:<chiamante>)`, con `:`.
4. **Task 3 e 4.** I tratti del tasto stanno in `<astspooldir>/monitor/<linkedid>-<epoch>-od.wav`.
   `yggdrasil` li trova alla chiusura della chiamata e li sposta in
   `recordings/<tenant>/AAAA/MM/GG/`. Inizio dall'epoch del nome, fine da `mtime`, durata
   dall'intestazione.
5. **Task 4.** La durata di un tratto di regola si legge dal WAV: `end - start` del passo
   comprende lo squillo.
6. **Task 5.** La registrazione si avvia dopo il primo ingresso. La fine è automatica
   all'uscita dell'ultimo. Dopo una riconnessione la registrazione in corso si tiene
   (scostamento 1 della spec). Il file si sposta da `spool/recording`.
7. **Supervisore.** Crea `asterisk-var/recordings` e `asterisk-var/spool/monitor` con `0700`,
   come le altre cartelle di lavoro.

## Riepilogo delle verifiche (`out/spike.log`)

```
PASS rule: una chiamata con due regole produce un solo file
PASS rule: la seconda regola trova YGG_REC e non avvia nulla
PASS rule: A sente la musica mentre squilla (Dial con m)
PASS rule: WAV mono 8 kHz 16 bit
PASS rule: durata del file = tempo collegato (niente musica dello squillo)
PASS rule: nel file si sentono entrambe le parti (A 440 Hz e B 1000 Hz)
PASS rule: intestazione del WAV coerente (file chiuso)
PASS rule: hangup handler: un passo «recording» con file, inizio e fine
PASS rule: il nome del file contiene il linkedid della chiamata
PASS key: il primo *1 di A avvia un file
PASS key: il secondo *1 ferma: il primo tratto è chiuso a metà chiamata (intestazione coerente)
PASS key: il primo tratto non cresce più dopo il secondo *1
PASS key: il terzo *1 (A) avvia un secondo tratto, un file nuovo
PASS key: il quarto *1 (A) lo ferma
PASS key: bip a entrambe le parti a ogni avvio e arresto (TOUCH_MIXMONITOR_MESSAGE_START/STOP)
PASS key: tratto 1796041921.2-1796041923-od.wav: WAV mono 8 kHz 16 bit con A e B
PASS key: tratto 1796041921.2-1796041932-od.wav: WAV mono 8 kHz 16 bit con A e B
PASS key: tratto 1796041921.2-1796041940-od.wav: WAV mono 8 kHz 16 bit con A e B
PASS key: nome = <TOUCH_MIXMONITOR_PREFIX>-<epoch>-<TOUCH_MIXMONITOR>.<FORMAT> in spool/monitor
PASS key: scoperta: l'hangup handler dà il prefisso (linkedid), i tratti si trovano con spool/monitor/<prefisso>-*
PASS key: i tratti sono tutti chiusi quando arriva il passo dell'hangup handler
PASS key: Queue X: *1 di A avvia un file
PASS key: Queue X: il secondo *1 di A lo ferma
PASS key: Queue: anche qui l'hangup handler dà il prefisso
PASS keyrule: automixmon nativo NON rispetta YGG_REC (atteso: un secondo file o la regola fermata)
PASS keyrule: 622: con YGG_REC=1 il *1 non avvia né ferma nulla
PASS keyrule: 622: *1 dà il bip d'errore (beeperr) a chi lo preme, A e B
PASS keyrule: 622: l'altra parte non sente il bip d'errore (solo chi preme)
PASS keyrule: tratto a richiesta avviato da A (sul canale di B)
PASS keyrule: la regola chiude il tratto a richiesta (file chiuso, non cresce)
PASS keyrule: la regola avvia il suo file
PASS keyrule: dopo la regola *1 non avvia nulla
PASS announce: 650: il chiamato (B) sente conf-now-recording
PASS announce: 650: il chiamante (A) sente il bip
PASS announce: 650: un file
PASS announce: 650: il file comincia dopo l'avviso (durata = tempo dalla risposta ad A)
PASS announce: 654: il chiamato (B) sente conf-now-recording
PASS announce: 654: il chiamante (A) sente il bip
PASS announce: 654: un file
PASS announce: 654: il file comincia dopo l'avviso (durata = tempo dalla risposta ad A)
PASS announce: 651: A sente conf-now-recording prima del collegamento (rotta in entrata)
PASS announce: 652: A sente conf-now-recording prima del collegamento (coda)
PASS announce: 653: A sente beep prima del collegamento (rotta in entrata senza audio)
PASS transfer: 660 cieco: un solo file, la registrazione continua dopo il trasferimento (nel file si sente C)
PASS transfer: 660 cieco: un solo passo recording
PASS transfer: 660 assistito: un solo file, la registrazione continua dopo il trasferimento (nel file si sente C)
PASS transfer: 660 assistito: un solo passo recording
PASS transfer: 661 cieco: un solo file, la registrazione continua dopo il trasferimento (nel file si sente C)
PASS transfer: 661 cieco: un solo passo recording
PASS transfer: 661 assistito: un solo file, la registrazione continua dopo il trasferimento (nel file si sente C)
PASS transfer: 661 assistito: un solo passo recording
PASS transfer: 660 uscente: il tratto finisce quando esce il canale registrato (niente C nel file)
PASS transfer: 660 uscente: un solo passo recording
PASS conference: un nome assoluto resta dentro spool/recording (la / iniziale si perde)
PASS conference: su un bridge vuoto la registrazione finisce da sola, senza audio (durata 0)
PASS conference: un nome con .. è rifiutato
PASS conference: POST /bridges/{id}/record con un nome a sottocartelle accettato
PASS conference: RecordingStarted ricevuto
PASS conference: con un partecipante ancora dentro la registrazione continua
PASS conference: all'uscita dell'ultimo la registrazione finisce da sola (RecordingFinished)
PASS conference: il file è in spool/recording/<nome>.wav, cartelle create
PASS conference: WAV mono 8 kHz 16 bit con B e C
PASS conference: sala riaperta: file nuovo, chiuso all'uscita dell'unico partecipante
PASS conference: dopo la riconnessione la registrazione è ancora viva (nessun file nuovo necessario)
PASS conference: ripresa in un file nuovo dopo la riconnessione
PASS conference: uscita dell'ultimo a WebSocket chiuso: dopo la riconnessione la registrazione non è più live (404) ed è fra le stored (200)
PASS perms: Asterisk gira come yggdrasil
PASS perms: i file sono di yggdrasil
PASS perms: yggdrasil legge un file
PASS perms: yggdrasil cancella un file
PASS perms: yggdrasil sposta un file di conferenza da spool/recording a recordings (rename)
PASS perms: yggdrasil cancella l'intera cartella del tenant
fine: 72 PASS, 0 FAIL
```
