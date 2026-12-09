# Prova delle chiamate degli interni in Stasis (Fase 4, pezzo 4, Task 1)

Data: 2026-12-09. Spec: `docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md` (§17).
Piano: `docs/superpowers/plans/2026-12-10-phase4-stasis-calls.md`, Task 1. Decisione: ADR-0005.

## Esito in breve

| | Comportamento | Verdetto |
|---|---|---|
| V1 | Chi chiama, senza risposta, nel bridge `mixing` con la gamba: 180, 183 con audio, risposta | **REALIZZABILE** |
| V2 | `T` della subroutine con il WebSocket aperto e l'app che non risponde | **REALIZZABILE** |
| V3 | `IMPORT` e `SHARED` per `uniqueid` | **REALIZZABILE** |
| V4 | `POST /channels/create` con `originator`, `channelId`, `otherChannelId`; `dial` senza `timeout` | **REALIZZABILE** |
| V5 | `HANGUPCAUSE` scritta da ARI | **REALIZZABILE** (conferma il design: nessun effetto) |
| V6 | Attesa del chiamato e di chi chiama | **REALIZZABILE** |
| V7 | REFER cieco e assistito del chiamato e di chi chiama | **REALIZZABILE** |
| V8 | Tasto `*1` di chi chiama attraverso bridge e gamba | **REALIZZABILE CON AVVERTENZA**: `last` vuoto nel marcatore |
| V9 | Variabili ereditate | **REALIZZABILE** (l'`originator` le eredita già) |
| V10 | Codici verso chi chiama con le due strade | **REALIZZABILE CON AVVERTENZA**: `Hangup()` senza causa dopo un `Dial` fallito |

Nessun ripiego del §17 serve: la subroutine, la gamba e il flusso del server restano quelli della
spec. Le due avvertenze sono vincoli di realizzazione (in fondo). Quella di V10 non ha ripiego
nel §17 ed è risolta con un Ruling del Task 1, applicato alla spec (§7.3, §11, §17) e al piano
(Task 2).

## Ambiente

- Asterisk 22.11.0 del tarball `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`,
  estratto in un container Debian 12 (`DEBIAN_IMAGE` di `asterisk-build/versions.env`) senza
  rete, come la prova del 2026-11-24. Configurazione come `asterisk_config.rs`: directory,
  `autoload = yes`, `http.conf`, `ari.conf` con `channelvars = CHANNEL(linkedid)`,
  `features.conf` del prodotto (`automixmon => *1`, `ygg_recdeny`), musica d'attesa `default`.
  Più `pjsip.conf`, `extensions.conf` e `voicemail.conf` della prova.
- Telefoni del tenant `acme` senza autenticazione (identificati dallo user del From, che è il
  nome dell'endpoint): A = `acme-100` «Mario» (porta 5071, `YGG_OD=100`), B = `acme-101`
  «Luigi» (5072, casella vocale 101), C = `acme-102` «Anna» (5073), `acme-103` senza contatto.
  Trunk `acme-prov` su `127.0.0.2:5074`, riconosciuto per indirizzo, chiamante `0699887755`.
  Endpoint con `direct_media = no`, `dtmf_mode = info` (il `*1` arriva con SIP INFO) e
  `TRANSFER_CONTEXT=tenant-acme`.
- Dialplan scritto a mano nella forma del generato: `tenant-acme` include `sys_internal` e la
  rotta `out_1`; ogni `Dial` è `Gosub(tenant-acme-sys_dial,s,1(D,T,O,${CONTEXT},${EXTEN}))`;
  `sys_dial` e `sys_dleg` come §7.1 e §7.2, con le 11 `LEG_INHERITED_VARS`. In più, solo nella
  prova, il passo `GotoIf($["${SPIKE_PLAIN}"="1"]?plain)` dopo il controllo del `Local`: con la
  globale `SPIKE_PLAIN=1` la subroutine fa il `Dial()` classico (strada «dial» delle fixture).
  Interni 100-104, 105 e 106 (casi di V10), 111 (tasto `*1`), 112 (V9), ring group 600 «tutti»
  (101 e 102, 20 s), rotta `_0X.` sul trunk, ingresso `from-trunk-acme-prov` verso 101,
  casella vocale `tenant-acme-vm_101` e `sys_odsetup`/`sys_odhh` come il generatore.
- Driver: `spike.py`, solo libreria standard più `python3-websocket`. UA SIP minimo come la
  prova del 2026-11-24 (risposta, solo squillo, 486, 183 con SDP e 2 s di RTP; re-INVITE
  `sendonly`; INFO; CANCEL; conta dei pacchetti RTP ricevuti). Il driver fa la parte
  dell'applicazione `yggdrasil-calls` come §6.2 e §8.2 (guardia, bridge, gamba, `dial`, risposta,
  esito con `SHARED`, chiusura, sostituzioni) su un WebSocket `app=yggdrasil-calls`. Un secondo
  WebSocket `app=yggdrasil&subscribeAll=true`, come `run_events`, registra le fixture.
- Riproduzione: `packaging/test/sipp/spike-stasis-calls/run.sh [v1 … v10 fx]`. Ogni fatto
  verificato stampa `PASS` o `FAIL`; il codice d'uscita è 1 se c'è un `FAIL`. Gli esiti vanno in
  `packaging/test/sipp/spike-stasis-calls/out/` (ignorata da git): `spike.log`,
  `asterisk-full.log` con il traffico SIP, `monitor.txt`, `fixtures/`. Il Dockerfile è quello di
  `spike-services`: la cache dell'immagine evita la rete.

Esiti dell'ultimo giro: tutte le prove PASS (v5 e v2 14, v4 7, v1 12, v3 5, v6 8, v8 4, v9 2,
v10 7, v7 8, fx 51). Per i due casi di V10 col `Hangup()` senza causa la prova verifica che il
codice **cambi**: è il comportamento di Asterisk che il Ruling di V10 corregge nel generatore.

## V2 — guardia con il WebSocket aperto — REALIZZABILE

- L'app riceve `StasisStart` di A (`args=["dial","acme"]`) e non fa nulla. Dopo **3,0 s**
  dall'INVITE B squilla: `T` di `sys_dial` azzera il limite e salta a `plain`, il `Dial()`
  classico parte. `StasisEnd` di A arriva sul WebSocket aperto; A riceve il 200 OK alla risposta
  di B; `YGG_SC_HANDLED` resta vuota; la chiamata resta in piedi oltre il limite (il `T` ha
  azzerato `TIMEOUT(absolute)`).
- Server che annulla la guardia dopo la scadenza (`StasisStart` letto con 4 s di ritardo):
  `POST /channels/{A}/variable?variable=TIMEOUT(absolute)&value=0` → **409** (canale non più in
  Stasis). Il server abbandona, nessuna gamba creata, A collegato dal `Dial()` classico.
- Applicazione non connessa (WebSocket `yggdrasil-calls` chiuso): `Stasis()` torna subito
  (B squilla dopo 0,00 s), `STASISSTATUS=FAILED`, `Dial()` classico. Prova del Ruling 7 del
  piano.

## V4 — gamba con `create` e `dial` — REALIZZABILE

Sequenza dell'app, tutte con esito atteso: `POST /channels/{A}/variable TIMEOUT(absolute)=0` →
204; `POST /bridges?type=mixing&bridgeId=ygg-call-{uid}` → 200; `addChannel` A → 204;
`POST /channels/create?endpoint=Local/{uid}@tenant-acme-sys_dleg/n&app=yggdrasil-calls&appArgs=leg,acme&channelId=ygg-leg-{uid}&otherChannelId=ygg-leg-{uid}-2&originator={uid}`
→ 200; `addChannel` della gamba → 204; `POST /channels/ygg-leg-{uid}/dial?caller={uid}` → 204.

- Nomi: `Local/{uid}@tenant-acme-sys_dleg-00000000;1` con id `ygg-leg-{uid}`, `;2` con id
  `ygg-leg-{uid}-2`. Il `;1` entra in Stasis con `args=["leg","acme"]`.
- `linkedid` di A su `;1`, `;2` e sul canale del chiamato.
- Bridge `ygg-call-{uid}`: `bridge_type=mixing`, `bridge_class=stasis`, canali A e `;1`; A resta
  `Ring` finché la gamba non risponde.
- C in solo squillo (`Dial(PJSIP/acme-102,,)` senza tempo): ancora in squillo dopo **64 s**,
  nessuna interruzione. CANCEL di A → 487 ad A; il server chiude la gamba
  (`DELETE /channels/ygg-leg-{uid}?reason=normal`) e il bridge; C riceve il CANCEL; nessun
  canale rimasto.
- Il canale del chiamato ha `dialplan.exten` = l'`uniqueid` di A (l'exten del `;2`), non il
  numero composto: per il registro serve `YGG_SC_ORIGIN` (§9 della spec).

## V5 — `HANGUPCAUSE` scritta da ARI — REALIZZABILE (conferma)

Exten 900: `Stasis(yggdrasil-calls,v5)`, poi `Set(GLOBAL(V5_AFTER)=${DIALSTATUS}|${HANGUPCAUSE}|${YGG_DIALCAUSE})`.
L'app scrive `HANGUPCAUSE=17`, `DIALSTATUS=BUSY`, `YGG_DIALCAUSE=17` (tre 204) e fa `continue`.
`GET …/variable?variable=HANGUPCAUSE` dà `0`; il dialplan legge `BUSY|0|17`. La causa non si
scrive: `YGG_DIALCAUSE` resta necessaria (§7.3); `DIALSTATUS` scritta da ARI vale nel dialplan.

## V1 — bridge prima della risposta — REALIZZABILE

Per ogni strada (Stasis e `Dial()` classico) la stessa prova:

| Verifica | Stasis | Dial classico |
|---|---|---|
| provvisori ad A, B risponde dopo 3 s | 100, 180 | 100, 180 |
| stato di A durante lo squillo | `Ring` | `Ring` |
| 200 OK ad A | a 3,0 s | a 3,0 s |
| provvisori ad A, trunk con 183 + 2 s di RTP | 100, 183 con SDP | 100, 183 con SDP |
| pacchetti RTP ad A in 1,5 s prima della risposta | 75 | 75 |
| 200 OK ad A alla risposta del trunk | sì | sì |

Alla risposta del `;2` Asterisk porta in `Up` il `;1` e, nello stesso millisecondo, A: il 200 OK
lo manda Asterisk (l'operazione `dial` con `caller` o il bridge), prima del
`POST /channels/{A}/answer` del server, che resta idempotente (204).

## V3 — `IMPORT` e `SHARED` per `uniqueid` — REALIZZABILE

- Sul `;2`: `YGG_SC_FROM` = `uniqueid` di A; `CALLERID(all)` = `"Mario" <100>`;
  `CALLERID(pres)` = `allowed_not_screened`. L'INVITE a B ha `From: "Mario" <sip:100@…>`.
- C occupato (486): il `;2` scrive `SHARED(YGG_SC_RESULT,{uid})=BUSY,17`;
  `GET /channels/{A}/variable?variable=SHARED(YGG_SC_RESULT)` → `BUSY,17`; il server scrive
  `DIALSTATUS`, `YGG_DIALCAUSE`, `YGG_SC_HANDLED=1`, `continue`; A riceve 486.
- `Set(YGG_SC_ORIGIN=${ARG4},${ARG5})` scrive l'intero `tenant-acme,101` (la virgola resta nel
  valore).
- Il `Gosub` con argomenti che contengono parentesi (`U(tenant-acme-rga_commerciale^101^1^0)`)
  e con `${FILTER(…,…)}` (rotta in uscita) funziona: le variabili sono sostituite prima e le
  parentesi annidate non separano gli argomenti.

## V6 — attesa — REALIZZABILE

Per ogni strada: B manda re-INVITE `sendonly` → A riceve **100** pacchetti RTP in 2 s (musica
d'attesa), `ChannelHold` sul canale di B; B riprende, poi A manda `sendonly` → B riceve **100**
pacchetti in 2 s, `ChannelHold` sul canale di A. Stessi numeri con il `Dial()` classico. La gamba
senza `/m` basta: il ripiego non serve.

## V7 — trasferimenti — REALIZZABILE

Tutti e quattro: REFER → 202, NOTIFY finale «SIP/2.0 200 OK», le due parti rimaste parlano,
nessun canale rimasto dopo la chiusura. Forme osservate (coerenti con c1 e c2 della prova del
2026-11-24):

- **Chiamato trasferisce alla cieca** (B → 102): il trasferito è il `;2`, che esce dal `Dial` di
  `sys_dleg` ed esegue `tenant-acme,102`; lì il `Gosub` vede un `Local` e fa il `Dial` classico
  verso C. A resta nel bridge del server con il `;1`. Nessun evento sul WebSocket dell'app oltre
  a quelli della chiamata.
- **Chi chiama trasferisce alla cieca** (A → 102): `StasisStart` di
  `Local/102@tenant-acme-…;1`, `args=[]`, `replace_channel=PJSIP/acme-100-…` (A), che entra nel
  bridge del server; `BridgeBlindTransfer` (`result=Success`, `transferee=` il `;1` della gamba,
  `replace_channel=` il `Local/102…;1`); `StasisEnd` di A. Il `;2` di `Local/102…` fa il `Dial`
  classico verso C.
- **Chiamato trasferisce con consultazione** (B consulta 102, poi REFER con `Replaces`): anche
  la consultazione di B passa da Stasis (seconda sessione, bridge `ygg-call-{uid di B2}`).
  `BridgeAttendedTransfer` `destination_type=link`, `transferer_first_leg=PJSIP/acme-101` (nel
  bridge del `Dial` con il `;2` della prima gamba), `transferer_second_leg=PJSIP/acme-101`
  (chi chiama della seconda sessione), `transferee=` il `;2` della prima gamba,
  `transfer_target=` il `;1` della seconda. `StasisStart` di `Local/_attended@transfer-…;2` con
  `replace_channel=` B2, nel bridge della seconda sessione. Catena finale: A ↔ bridge 1 ↔ gamba 1
  ↔ `Local/_attended` ↔ bridge 2 ↔ gamba 2 ↔ C.
- **Chi chiama trasferisce con consultazione** (A consulta 102): entrambi i canali di A sono in
  una sessione; `Local/_attended@transfer-…;1` sostituisce A nel bridge della prima sessione e
  `…;2` sostituisce A2 in quello della seconda (due `StasisStart` con `replace_channel`).

Il driver ha mostrato due vincoli per il Task 5 (sotto): il canale che sostituisce va legato alla
sessione, e la fine si riconosce anche da `StasisEnd`, perché un canale uscito da Stasis non
manda più `ChannelDestroyed` all'app.

## V8 — tasto `*1` — REALIZZABILE CON AVVERTENZA

Exten 111: `sys_odsetup` (come il generatore) su A, poi il `Gosub` con opzioni `X`. A manda
`*` e `1` con INFO. `AutoMixMonitor used to record call. Filename: {linkedid}-{epoch}-od.wav`;
`MixMonitor` parte sul canale di B (il pari del `;2` nel bridge del `Dial`); il file
`spool/monitor/{linkedid}-{epoch}-od.wav` esiste (6764 byte). `TOUCH_MIXMONITOR_OUTPUT` è su B e
sul `;2`, **non** su A. Alla fine l'hangup handler di A emette
`YggStep,kind: recording,origin: on_demand,subject: 100,linkedid: {linkedid},last: ,end: …`:
il marcatore c'è, ma con `last` vuoto. `recordings::on_demand_files` trova i tratti dal prefisso
del `linkedid`; senza `last` la fine dell'ultimo tratto viene dalla modifica del file invece che
dall'istante del marcatore (differenza di millisecondi). Il ripiego del §17 (Dial classico con
`X`) non serve.

## V9 — variabili ereditate — REALIZZABILE

`__YGG_XCLASS=base` e `__YGG_REC_TRUNK=prov` scritte su A prima del `Gosub` arrivano al canale di
C. Una variabile `__SPIKE_NOT_IMPORTED`, **non** importata da `sys_dleg`, arriva lo stesso a
`;1`, `;2` e al chiamato: `create` con `originator` (o `dial` con `caller`) eredita già le
variabili `__`. L'import esplicito resta come nella spec (non costa e non dipende da questo).

## V10 — codici verso chi chiama — REALIZZABILE CON AVVERTENZA

| Caso | Stasis | Dial classico |
|---|---|---|
| occupato, 486 dal telefono (102) | 486 Busy Here | 486 Busy Here |
| `Busy()` del dialplan dopo CHANUNAVAIL (104) | 486 Busy Here | 486 Busy Here |
| non registrato, fine del dialplan (103) | 503 Service Unavailable | 503 Service Unavailable |
| nessuna risposta verso la voicemail (101) | 200 OK (dopo 100, 180) | 200 OK (dopo 100, 180) |
| `Hangup()` dopo CHANUNAVAIL (105) | **603 Decline** | **404 Not Found** |
| `Hangup(${YGG_DIALCAUSE})` dopo CHANUNAVAIL (106) | 404 Not Found | 404 Not Found |
| trunk occupato, poi `Hangup()` della rotta | **603 Decline** | **486 Busy Here** |

I casi della spec sono uguali. La differenza viene dal `Hangup()` senza argomento dopo un `Dial`
fallito: con il `Dial()` classico il canale di chi chiama ha già la causa del `Dial` (3, 17…) e
chan_pjsip la traduce (404, 486); con Stasis la causa resta 0, `Hangup()` mette 16 e chan_pjsip
risponde 603. ARI non può scrivere la causa (V5). `Hangup(${YGG_DIALCAUSE})` dà lo stesso codice
nelle due strade (con il `Dial()` classico `YGG_DIALCAUSE` è `${HANGUPCAUSE}`, la stessa causa).
Il §17 non ha un ripiego per V10: vedi il Ruling sotto.

**Ruling (Task 1)**: il generatore scrive `Hangup(${YGG_DIALCAUSE})` al posto di ogni `Hangup()`
senza argomento dei context del tenant che il canale di chi chiama può raggiungere dopo un
`Gosub` verso `sys_dial` (fine della rotta in uscita, destinazione «riaggancia», fine degli exten
dopo il `Dial`), esclusi gli exten `h` e le subroutine degli hangup handler — perché è l'unico
modo per avere lo stesso codice SIP delle due strade senza che il server scriva la causa, che ARI
non permette, e con il `Dial()` classico il valore è la causa che il canale ha già — costo: un
cambio in più nel testo del dialplan (Task 2, test `hangup_keeps_dial_cause`) e, con un esito
illeggibile (`YGG_DIALCAUSE=0`), `Hangup(0)` scrive un avviso nel log di Asterisk e chiude con
16 come oggi `Hangup()`.

## Fixture

Nove scene, ognuna con la strada di Stasis (`-stasis`) e con la subroutine forzata a `plain`
(`-dial`), registrate dal WebSocket `app=yggdrasil&subscribeAll=true` in
`crates/yggdrasil-server/tests/fixtures/cdr/stasis/<scena>-{stasis,dial}.jsonl`: un evento ARI
per riga, come arriva, con `channelvars` `CHANNEL(linkedid)`. Tolte solo le `ChannelVarset` di
`RTPAUDIOQOS*` (statistiche RTP, nessun dato utile). La rete della prova è la loopback del
container (`--network none`): gli unici indirizzi sono `127.0.0.1` (`SIPDOMAIN`), come nelle
fixture esistenti; `asterisk_id` è `00:00:00:00:00:00`.

| Scena | Cosa | Righe stasis / dial |
|---|---|---|
| `internal_answered` | A → 101, B risponde, 2 s, A riaggancia | 145 / 82 |
| `internal_no_answer_voicemail` | A → 101, B squilla 6 s, voicemail `u`, A riaggancia dopo 3 s | 143 / 75 |
| `busy` | A → 102, C risponde 486 | 119 / 54 |
| `outbound_answered` | A → 0612345678, rotta `nazionali`, trunk risponde | 149 / 78 |
| `inbound_answered` | trunk (0699887755) → 0612000100, rotta `diretta`, B risponde | 146 / 75 |
| `callee_blind_transfer` | A → 101, B REFER cieco verso 102, C risponde | 220 / 176 |
| `caller_blind_transfer` | A → 101, A REFER cieco verso 102, C risponde | 259 / 177 |
| `callee_attended_transfer` | A → 101, B in attesa consulta 102, REFER con `Replaces` | 337 / 190 |
| `ring_group_all` | A → 600, ring group «tutti» 101 e 102, B risponde | 292 / 220 |

Forma della strada di Stasis vista dal registro (per il Task 3):
- canale di chi chiama in `tenant-acme-sys_dial`, `s`, con `ChannelVarset` di `YGG_SC_DIAL`,
  `YGG_SC_TIMEOUT`, `YGG_SC_OPTIONS`, `YGG_SC_ORIGIN` (`tenant-acme,101`), `YGG_SC_HANDLED`;
- `BridgeCreated` ed `ChannelEnteredBridge` di `ygg-call-{uid}` (chi chiama, poi il `;1`);
- un `Dial` **senza `caller`** con `peer` = il `;1` e `dialstring` = `{uid}@tenant-acme-sys_dleg/n`
  (l'operazione `dial` di ARI), con i suoi `RINGING` e `ANSWER`;
- il `Dial` vero ha `caller` = `Local/{uid}@tenant-acme-sys_dleg-…;2` e `peer` = il telefono; il
  canale del telefono ha `dialplan.exten` = `{uid}`;
- senza risposta: `ChannelVarset` `SHARED(YGG_SC_RESULT)` su chi chiama (`BUSY,17`,
  `NOANSWER,0`), poi `DIALSTATUS`, `YGG_DIALCAUSE`, `YGG_SC_HANDLED=1` scritte dal server e i passi
  dopo il `Gosub` (voicemail);
- dopo la risposta il server chiude la gamba (`ChannelHangupRequest` del `;1` con causa 32, poi
  `ChannelDestroyed` con 16).

## Vincoli per i task successivi

1. **Task 2 (dialplan)**: subroutine e gamba come §7.1 e §7.2, senza ripieghi (nessun salto a
   `plain` per `YGG_OD_DIAL`, gamba senza `/m`). In più il Ruling di V10:
   `Hangup()` → `Hangup(${YGG_DIALCAUSE})` nei context del tenant raggiungibili da chi chiama
   dopo il `Gosub`, esclusi `h` e hangup handler; test `hangup_keeps_dial_cause`. I `Gosub` con
   parentesi annidate e `${FILTER(…,…)}` negli argomenti funzionano.
2. **Task 3 (storico)**: oltre al §9, ignorare il `Dial` senza `caller` il cui `peer` è il `;1`
   di una gamba `sys_dleg` (è l'operazione `dial` di ARI); il canale del telefono chiamato ha
   come exten l'`uniqueid` di chi chiama; `YGG_SC_ORIGIN` arriva con la virgola
   (`<context>,<exten>`). Le gambe `Local/_attended@transfer` e `Local/<n>@tenant-…` dei
   trasferimenti di chi chiama entrano nel bridge `ygg-call-*` con `replace_channel`.
3. **Task 4 (ARI e sessione)**: la scrittura tardiva della guardia risponde **409**; `answer` di
   chi chiama dopo la risposta della gamba risponde 204 anche se Asterisk lo ha già risposto.
   `Transfer` deve legare alla sessione **il canale nuovo** (quello di `StasisStart` con
   `replace_channel`), non solo togliere il sostituito.
4. **Task 5 (runner e dispatcher)**: la fine di una parte si riconosce da `StasisEnd` oltre che da
   `ChannelDestroyed`: dopo `StasisEnd` l'app non riceve più `ChannelDestroyed` di quel canale
   (caso `Local/_attended;2`). Con la consultazione di un interno anch'essa in Stasis, un
   trasferimento assistito lega due sessioni con un `Local/_attended`: ognuna si chiude quando
   nel suo bridge resta un canale solo.
5. **Task 6 (f4d)**: nessun caso tolto. Il caso 4 (183 con audio dal trunk) e il caso 8 (server
   fermo, guardia) valgono come nella spec. Il codice SIP dopo un trunk occupato su una rotta va
   provato (Ruling di V10).
6. **Registrazioni**: con il tasto `*1` il marcatore `on_demand` arriva con `last` vuoto; i tratti
   si trovano dal `linkedid` come oggi. Nessun cambio al codice delle registrazioni in questo
   pezzo; annotato per la Fase 11.

## Registro della prova (estratto)

```
v2:  PASS dopo circa 3 s B squilla con il Dial classico (3.0 s dall'INVITE)
v2:  PASS POST variable TIMEOUT(absolute)=0 tardivo rifiutato con 404 o 409 ([('…', 409)])
v2:  PASS Stasis() torna subito: B squilla in meno di 1 s (0.00 s)
v2:  PASS STASISSTATUS=FAILED ('FAILED')
v4:  PASS linkedid di chi chiama sul ;1, sul ;2 e sul chiamato
v4:  PASS squillo oltre 60 s senza interruzione
v5:  PASS HANGUPCAUSE scritta da ARI senza effetto sul dialplan (BUSY|0|17)
v1:  PASS [stasis] 183 con SDP a chi chiama dal trunk ([(100, False), (183, True)])
v1:  PASS [stasis] audio prima della risposta (> 40 pacchetti in 1,5 s) (75)
v3:  PASS SHARED(YGG_SC_RESULT) letta da ARI su chi chiama ('BUSY,17')
v6:  PASS [stasis] il chiamato mette in attesa: musica a chi chiama (> 50 pacchetti in 2 s) (100)
v6:  PASS [stasis] chi chiama mette in attesa: musica al chiamato (> 50 pacchetti in 2 s) (100)
v8:  PASS l'hangup handler di chi chiama emette il suo UserEvent (… "last": "" …)
v9:  NOTA variabile __SPIKE_NOT_IMPORTED (non importata) su ;1, ;2, chiamato: 'si' 'si' 'si'
v10: PASS Hangup() dopo CHANUNAVAIL: codice diverso (stasis 603 Decline / dial 404 Not Found)
v10: PASS Hangup(${YGG_DIALCAUSE}) dopo CHANUNAVAIL (404 / 404)
v10: PASS trunk occupato, poi Hangup() della rotta: codice diverso (stasis 603 Decline / dial 486 Busy Here)
v7:  PASS (×4) REFER e NOTIFY 200, parti rimaste in linea; nessun canale rimasto
fx:  51 PASS, 0 FAIL
```
