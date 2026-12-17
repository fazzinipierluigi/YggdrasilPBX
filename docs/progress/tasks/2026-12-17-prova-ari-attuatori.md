# Prova ARI degli attuatori (Fase 5, pezzo 2, Task 1)

Data: 2026-12-17. Spec: `docs/superpowers/specs/2026-12-17-phase5-engine-actuators-design.md`
(§7.4). Piano: `docs/superpowers/plans/2026-12-17-phase5-engine-actuators.md`, Task 1.

## Esito in breve

| Voce (§7.4) | Comportamento | Verdetto |
|---|---|---|
| 1 | `TIMEOUT(absolute)` riscritto dal server via ARI con il canale in Stasis; `T` allo scadere | **REALIZZABILE** |
| 2 | `POST /channels/{id}/ring` su un canale non risposto: telefono e trunk ricevono 180 | **REALIZZABILE** |
| 3 | `continue` verso un exten `g…` che fa `Gosub(sys_dial…)`: la chiamata entra in `yggdrasil-calls` e resta controllabile | **REALIZZABILE CON AVVERTENZA**: un `continue` verso un exten che non esiste risponde 204 e Asterisk chiude il canale senza passare da `err` |
| 4 | `ChannelDtmfReceived` durante una riproduzione e durante l'attesa | **REALIZZABILE** (RFC 4733 e SIP INFO); la riproduzione non si ferma da sé |
| 5 | `;2` della consultazione di un cieco dall'API verso il 600 in Stasis: audio e riaggancio arrivano al trasferito | **REALIZZABILE** |

Nessuna voce è irrealizzabile e nessun ripiego del §7.4 serve: il piano può partire. L'avvertenza
della voce 3 smentisce una frase del §7.2 («se la destinazione è sparita il `continue` fallisce e
vale l'errore»): ARI non rifiuta il `continue`. Correzione adottata (vincoli T4-3 e T6-4): exten
`i` verso `err` nel context dell'attuatore e controllo `DIALPLAN_EXISTS` del server prima del
`continue`. Esecuzione completa: **128 PASS, 0 FAIL**.

## Ambiente

- Asterisk 22.11.0 del tarball `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`,
  estratto in un container Debian 12 (`DEBIAN_IMAGE` di `asterisk-build/versions.env`, più
  `python3`, `python3-websocket`, `curl`, `sip-tester` come `packaging/test/sipp/Dockerfile.spike`)
  avviato con `--network none` e nome `spike-f5b-<PID>`, tolto alla fine (`--rm`). Configurazione
  come le prove precedenti (`inside.sh` di `spike-call-commands`): `asterisk.conf`, `autoload`,
  `http.conf` su 127.0.0.1:8088, `ari.conf` (utente `spike`), `musiconhold.conf`, `logger.conf`.
- Telefoni e trunk: UA SIP minimo in Python (lo stesso di `packaging/test/sipp/spike-call-commands/spike.py`,
  senza autenticazione, contatti statici): A = `acme-100` (5071), B = `acme-101` (5072),
  C = `acme-102` (5073), trunk `acme-prov` su 127.0.0.2:5074 riconosciuto per indirizzo. Endpoint
  con `dtmf_mode = rfc4733` (il predefinito, come gli interni generati), C con `dtmf_mode = info`.
  L'SDP dei telefoni offre `PCMA` e `telephone-event/8000` (payload 101); ogni telefono manda RTP
  con un byte suo, così chi riceve sa chi sente. Come nella prova del 2026-11-24 i telefoni non
  sono scenari SIPp: servono a contare RTP, mandare cifre RFC 4733 e INFO e tenere più dialoghi.
- Driver ARI nello stesso file: tre WebSocket, `yggdrasil-heimdall` (la parte del server della
  spec: registra gli eventi, le azioni le fanno le prove una alla volta), `yggdrasil-calls`
  (sessioni del pezzo 4 della Fase 4 e comandi di ADR-0006, copiati da `spike-call-commands`) e
  `yggdrasil` (eventi utente dei marcatori).
- Dialplan: quello di `spike-call-commands` (interni con `sys_dial` e `sys_dleg`, cieco
  `sys_cmdtr_101`) più il context di un attuatore nella forma del §7.2. Le globali `F5B_*`
  registrano chi esegue `T`, `err`, `g…`, `i` e la priorità dopo `Stasis()`, e quando:

  ```ini
  [tenant-acme-sys_internal]
  exten => 600,1,Goto(tenant-acme-act_600,s,1)
  exten => 601,1,Goto(tenant-acme-act_601,s,1)

  [from-trunk-acme-prov]
  exten => _X.,1,Goto(tenant-acme-sys_internal,600,1)

  [tenant-acme-act_600]
  exten => s,1,Set(YGG_HOPS=$[0${YGG_HOPS} + 1])
   same => n,GotoIf($[${YGG_HOPS} <= 8]?go)
   same => n,Hangup(1)
   same => n(go),Set(YGG_FLOW_HANDLED=)
   same => n,Set(TIMEOUT(absolute)=3)
   same => n,Stasis(yggdrasil-heimdall,actuator,acme,f5b600)
   same => n,Set(GLOBAL(F5B_AFTER)=${CHANNEL(name)} ${STASISSTATUS} ${EPOCH})
   same => n,GotoIf($["${YGG_FLOW_HANDLED}"="1"]?handled)
   same => n,Goto(err,1)
   same => n(handled),Hangup()
  exten => g0123456789ab,1,Set(TIMEOUT(absolute)=0)
   same => n,Set(GLOBAL(F5B_G)=${CHANNEL(name)} ${EPOCH})
   same => n,Gosub(tenant-acme-sys_dial,s,1(PJSIP/acme-101,,,${CONTEXT},${EXTEN}))
   same => n,Hangup(${YGG_DIALCAUSE})
  exten => err,1,Set(TIMEOUT(absolute)=0)
   same => n,Set(GLOBAL(F5B_ERR)=${CHANNEL(name)} ${EPOCH})
   same => n,Playback(ss-noservice)
   same => n,Hangup()
  exten => T,1,Set(GLOBAL(F5B_T)=${CHANNEL(name)} ${EPOCH})
   same => n,Goto(err,1)

  ; act_601: come act_600 (senza hop_guard) più
  exten => i,1,Set(GLOBAL(F5B_I)=${CHANNEL(name)} ${INVALID_EXTEN} ${EPOCH})
   same => n,Goto(err,1)
  ```

- Strumenti della prova (`run.sh`, `inside.sh`, `pjsip.conf`, `extensions.conf`, `spike.py`) in
  una cartella temporanea, **non nel repository**: il piano elenca per questo task solo questo
  resoconto e `DECISIONS.md`, e le prove usa e getta sono state tolte dal repository con V-03b.
  `run.sh <radice del worktree> [t1 t1f t2 t3 t4 t5]` costruisce l'immagine
  `yggdrasil-spike-f5b:latest` e lancia la prova; gli esiti in `out/` (`spike.log`,
  `asterisk-full.log`).

## Voce 1 — rete di sicurezza scritta dal server — REALIZZABILE

Prova `t1`, due varianti (WebSocket aperto e chiuso subito dopo la scrittura):

1. A chiama 600: `StasisStart` in `yggdrasil-heimdall`, `args=["actuator","acme","f5b600"]`,
   canale in stato `Ring` (non risposto).
2. `GET /channels/{id}/variable?variable=TIMEOUT(absolute)` → `2.997` (i 3 s del dialplan).
3. `POST /channels/{id}/variable?variable=TIMEOUT(absolute)&value=8` → 204; riletta subito →
   `7.999`.
4. A 4 s dalla scrittura (oltre i 3 s del dialplan) `T` non è eseguita e il canale è vivo.
5. `T` è eseguita dal canale di A **8,02 s** dopo la scrittura, in entrambe le varianti; `T` va a
   `err`, che risponde (A riceve 200), riproduce `ss-noservice` e chiude (BYE). La priorità dopo
   `Stasis()` non è eseguita. Con il WebSocket aperto il server riceve `StasisEnd` allo scadere.

Funziona su un canale **non risposto**: la risposta pigra (Ruling 15) non cambia nulla.

Prova `t1f`, ripieghi del §7.3:

- **server fermo** (nessuna azione): `T` a 3,05 s dall'ingresso in Stasis → `err` → BYE;
- **`continue` senza destinazione e senza `YGG_FLOW_HANDLED`**: 204, la priorità dopo `Stasis()`
  gira con `STASISSTATUS=SUCCESS`, `GotoIf` manda a `err`;
- **applicazione non connessa** (WebSocket chiuso e nessun canale: `GET
  /applications/yggdrasil-heimdall` → 404): `STASISSTATUS=FAILED` e `err` 0,05 s dopo l'INVITE.

## Voce 2 — `ring` su un canale non risposto — REALIZZABILE

Prova `t2`. Telefono (A chiama 600) e trunk (`acme-prov` chiama `0612345000`, `from-trunk` →
600):

- prima di `ring` il chiamante ha ricevuto solo `100 Trying` (nessun 180 né 183);
- `POST /channels/{id}/ring` → 204; **180 Ringing** al chiamante entro 50 ms;
- lo stato ARI del canale resta `Ring` (non diventa `Ringing`: è lo stato di chi chiama);
- `answer` dopo `ring` → 204 e 200 OK al chiamante; `DELETE` → BYE.

Il ripiego `Progress()` non serve.

## Voce 3 — `continue` verso `g…` e `yggdrasil-calls` — REALIZZABILE CON AVVERTENZA

Prova `t3`:

1. A chiama 600; il server scrive `TIMEOUT(absolute)=8`, manda `ring`, poi
   `YGG_FLOW_HANDLED=1`, `TIMEOUT(absolute)=0` e
   `POST /channels/{id}/continue?context=tenant-acme-act_600&extension=g0123456789ab&priority=1`
   → 204, 204, 204.
2. `StasisEnd` in `yggdrasil-heimdall`, poi, nello stesso istante e in quest'ordine, `StasisStart`
   **dello stesso canale** in `yggdrasil-calls` con `args=["dial","acme"]`; sul canale
   `YGG_SC_DIAL=PJSIP/acme-101` e `YGG_SC_ORIGIN=tenant-acme-act_600,g0123456789ab`.
3. La sessione del pezzo 4 crea bridge e gamba: B squilla, risponde, A riceve 200; A e B si
   sentono nei due sensi.
4. Oltre la rete di sicurezza (11 s dalla scrittura degli 8 s) nessuna `T`: l'azzeramento prima
   del `continue` e quello di `g…`/`sys_dial` tengono.
5. La chiamata resta controllabile: attesa (`cmd_hold`, 204 ×4, B non sente A) e ripresa (204,
   B risente A) di ADR-0006; il riaggancio di A arriva a B.

**Avvertenza — destinazione sparita.** `continue` verso un exten assente
(`extension=gdeadbeef0000`) risponde **204**: ARI non controlla l'exten. Il canale esce da Stasis
e Asterisk lo chiude subito:

```text
WARNING[504][C-0000000a] pbx.c: Channel 'PJSIP/acme-100-00000009' sent to invalid extension but no invalid handler: context,exten,priority=tenant-acme-act_600,gdeadbeef0000,1
```

A (non risposto) riceve `603 Decline`, senza l'audio d'errore. Il server non può accorgersene
dalla risposta del `continue`. Due correzioni provate, entrambe adottate:

- **`DIALPLAN_EXISTS` letto via ARI** prima del `continue`:
  `GET /channels/{id}/variable?variable=DIALPLAN_EXISTS(tenant-acme-act_600,g0123456789ab,1)` →
  `1`, con `gdeadbeef0000` → `0`; il server va allora a `err` (`continue` → 204, `err` eseguito,
  A riceve 200 e BYE);
- **exten `i`** nel context dell'attuatore (`act_601`): il `continue` verso l'exten assente
  esegue `i` con `INVALID_EXTEN=gdeadbeef0000`, poi `err` (A riceve 200, l'audio, BYE). Copre la
  modifica fra il controllo e il `continue`.

Non provato, segue dal dialplan di ADR-0005: un `g…` eseguito da un canale `Local` (il `;2` di
una consultazione, voce 5) passa da `sys_dial` al `Dial()` classico (`GotoIf` sul tipo
`Local`), quindi non entra in `yggdrasil-calls`; la chiamata resta controllabile dal lato del
bridge del server che tiene il `;1`.

## Voce 4 — cifre durante l'audio e durante l'attesa — REALIZZABILE

Prova `t4`, A con RFC 4733 e C con SIP INFO. Il server risponde, scrive `TIMEOUT(absolute)=60`,
il telefono manda 1 s di RTP, poi
`POST /channels/{id}/play?media=sound:demo-congrats` → 201 e `PlaybackStarted`:

- cifra `5` durante la riproduzione → `ChannelDtmfReceived` `digit=5` (`duration_ms` 160 con
  RFC 4733, 250 con INFO);
- la riproduzione **continua** (`GET /playbacks/{id}` → `playing` 0,5 s dopo): ARI non la ferma;
  `DELETE /playbacks/{id}` → 204 e `PlaybackFinished`;
- durante l'attesa (nessuna riproduzione) `7`, `#`, `*` → un `ChannelDtmfReceived` ciascuno con
  la cifra giusta; `1` e `2` di fila arrivano in ordine.

Il §7.4 metteva come ripiego «le cifre arrivate durante l'audio fermano l'audio se il passo lo
chiede, altrimenti si scartano»: non è un ripiego ma il meccanismo, perché l'evento arriva e la
riproduzione va fermata dal server (vincolo T6-5).

## Voce 5 — `;2` di una consultazione in Stasis — REALIZZABILE

Prova `t5`, due esiti. A chiama 101 (sessione del pezzo 4, B risponde); cieco dall'API per conto
di 101 verso 600 (`cmd_blind` di ADR-0006: B chiuso, gamba `Local/600@tenant-acme-sys_cmdtr_101/n`
nel bridge con A, `dial` del `;1`; tono del server spento per misurare l'audio):

- `StasisStart` in `yggdrasil-heimdall` del canale `Local/600@tenant-acme-sys_cmdtr_101-…;2`,
  id `ygg-cns-…-1-2` (l'`otherChannelId` del server), `args=["actuator","acme","f5b600"]`: gli
  argomenti del dialplan arrivano come per un telefono;
- `ring` sul `;2` → 204; l'app `yggdrasil-calls` riceve `Dial` `RINGING` per il `;1`; prima della
  risposta A non riceve RTP (0 pacchetti in 1 s);
- **esito `hangup`**: `TIMEOUT(absolute)=60` sul `;2`, `answer` → il `;1` passa a `Up`; `play`
  sul `;2` → A sente l'audio (100 pacchetti in 2 s); la cifra `9` di A (RFC 4733) arriva al `;2`
  come `ChannelDtmfReceived` (e al bridge del pezzo 4 come `ChannelDtmfReceived` di A);
  `DELETE` del `;2` → il `;1` sparisce subito, la sessione del pezzo 4 chiude A (BYE 0,56 s dopo);
- **esito `net`**: `TIMEOUT(absolute)=4` sul `;2` → `T` eseguita dal `;2` a 4,01 s, `err`
  risponde (il `;1` passa a `Up`), A sente l'audio d'errore (51 pacchetti in 1,5 s), il `;1`
  sparisce dopo `err`, A riceve BYE.

Il ripiego (limite dichiarato) non serve.

## Vincoli per i Task 4 e 6

Task 4 (dialplan in telephony):

- **T4-1.** Exten `s` come provato: `hop_guard`, `Set(YGG_FLOW_HANDLED=)`,
  `Set(TIMEOUT(absolute)=3)`, `Stasis(yggdrasil-heimdall,actuator,{slug},{id})`, poi
  `GotoIf($["${YGG_FLOW_HANDLED}"="1"]?…)` con `Goto(err,1)` altrimenti: copre `FAILED` e il
  `continue` senza destinazione. Nessun `Progress()` prima di `Stasis()`.
- **T4-2.** `err` e ogni `g…` cominciano con `Set(TIMEOUT(absolute)=0)`; `T` fa solo
  `Goto(err,1)`.
- **T4-3.** **Exten `i` nuovo** nel context dell'attuatore: `exten => i,1,Goto(err,1)`. Senza,
  un `continue` verso un `g…` sparito chiude la chiamata con 603 senza audio d'errore. Lo snapshot
  del context (`actuator_context_snapshot`) lo comprende; `every_goto_and_err_resets_timeout`
  resta valido (`i` passa da `err`).

Task 6 (applicazione Stasis):

- **T6-1.** Prima azione: `POST /channels/{id}/variable` `TIMEOUT(absolute)` = `total_s + 15`
  (risponde 204; `GET` della stessa variabile dà i secondi residui), poi `POST …/ring` se lo stato
  non è `Up`. Lo stato ARI dopo `ring` resta `Ring`: non usarlo per sapere se lo squillo è
  partito.
- **T6-2.** Il tenant e l'id vengono solo da `args` (anche per il `;2` di una consultazione, che
  arriva con gli stessi argomenti). `call.id` di un `;2` è l'id scelto dal pezzo 4
  (`ygg-cns-…-2`), non un `uniqueid` numerico: nessun formato presunto.
- **T6-3.** Dopo il proprio `continue` arriva `StasisEnd` (e poi `StasisStart` dello stesso id in
  `yggdrasil-calls`): la sessione finisce lì con l'esito già deciso (`goto` o `failed`), **non**
  come `caller_hangup`. Il riaggancio di chi chiama si riconosce da `ChannelHangupRequest` /
  `ChannelDestroyed` o da `StasisEnd` senza un `continue` del server in corso.
- **T6-4.** **Il 204 del `continue` non prova nulla**: prima del `continue` verso `g…` leggere
  `DIALPLAN_EXISTS({context},{g…},1)` con `GET /channels/{id}/variable`; `0` → esito `failed`,
  `continue` verso `err`. Ordine: `YGG_FLOW_HANDLED=1`, `TIMEOUT(absolute)=0`, `continue`
  (`context`, `extension`, `priority=1`). Verso `err`: `TIMEOUT(absolute)=0` e `continue`. Il
  test `failed_goto_continue_goes_to_err` del Review Focus 1 simula il valore `0` di
  `DIALPLAN_EXISTS` (o un errore della lettura), non un rifiuto del `continue`.
- **T6-5.** Le cifre arrivano come `ChannelDtmfReceived` (`digit` `0`-`9`, `*`, `#`; RFC 4733 e
  INFO) durante la riproduzione e fuori; ARI non ferma la riproduzione: per «interrompi con una
  cifra» il server fa `DELETE /playbacks/{id}` e aspetta `PlaybackFinished`; le cifre arrivate
  durante un audio che non si interrompe si scartano o si tengono secondo il passo (§8.2).
- **T6-6.** Riconciliazione: con il WebSocket chiuso e nessun canale `GET
  /applications/yggdrasil-heimdall` → 404; `T` scatta anche con il WebSocket chiuso. Un canale
  ritrovato senza sessione va a `err` come da §7.3.
- **T6-7.** `err` risponde (`Playback`): un chiamante da trunk che finisce in `err` riceve 200
  (addebito), come prevede il §7.3.

## Estratto delle verifiche (esecuzione completa del 2026-12-17)

`run.sh` con tutte le prove, codice d'uscita 0. Righe `PASS`/`FAIL`/`NOTA` di `out/spike.log`
tagliate a 200 caratteri; id dei canali ed epoch cambiano a ogni esecuzione.

```text
[0.51] PASS t1: [ws_aperto] StasisStart in yggdrasil-heimdall con args actuator,acme,f5b600 (['actuator', 'acme', 'f5b600'])
[0.51] PASS t1: [ws_aperto] canale non risposto in Stasis (Ring)
[0.51] PASS t1: [ws_aperto] TIMEOUT(absolute) del dialplan letto (circa 3 s) (2.996)
[0.51] PASS t1: [ws_aperto] POST variable TIMEOUT(absolute)=8 -> 204 (204)
[0.51] PASS t1: [ws_aperto] residuo letto subito dopo fra 7 e 8 s (7.999)
[4.52] PASS t1: [ws_aperto] a 4 s dalla scrittura (oltre i 3 s del dialplan) T non eseguita (-)
[8.53] PASS t1: [ws_aperto] T eseguita a circa 8 s dalla scrittura (8.02 s, PJSIP/acme-100-00000000 1797475396)
[8.53] PASS t1: [ws_aperto] T eseguita dal canale di A (PJSIP/acme-100-00000000 1797475396)
[8.54] PASS t1: [ws_aperto] T porta a err (PJSIP/acme-100-00000000 1797475396)
[8.54] PASS t1: [ws_aperto] err risponde (Playback) e A riceve 200 ((200, 'SIP/2.0 200 OK'))
[9.54] PASS t1: [ws_aperto] A riceve l'audio d'errore (27 pacchetti)
[14.00] PASS t1: [ws_aperto] A riceve BYE dopo l'audio (remote)
[14.00] PASS t1: [ws_aperto] priorità dopo Stasis() non eseguita (-)
[14.00] PASS t1: [ws_aperto] StasisEnd al server allo scadere
[14.51] PASS t1: [ws_chiuso] StasisStart in yggdrasil-heimdall con args actuator,acme,f5b600 (['actuator', 'acme', 'f5b600'])
[14.51] PASS t1: [ws_chiuso] canale non risposto in Stasis (Ring)
[14.51] PASS t1: [ws_chiuso] TIMEOUT(absolute) del dialplan letto (circa 3 s) (2.997)
[14.51] PASS t1: [ws_chiuso] POST variable TIMEOUT(absolute)=8 -> 204 (204)
[14.51] PASS t1: [ws_chiuso] residuo letto subito dopo fra 7 e 8 s (7.999)
[18.51] PASS t1: [ws_chiuso] a 4 s dalla scrittura (oltre i 3 s del dialplan) T non eseguita (-)
[22.53] PASS t1: [ws_chiuso] T eseguita a circa 8 s dalla scrittura (8.02 s, PJSIP/acme-100-00000001 1797475410)
[22.53] PASS t1: [ws_chiuso] T eseguita dal canale di A (PJSIP/acme-100-00000001 1797475410)
[22.54] PASS t1: [ws_chiuso] T porta a err (PJSIP/acme-100-00000001 1797475410)
[22.54] PASS t1: [ws_chiuso] err risponde (Playback) e A riceve 200 ((200, 'SIP/2.0 200 OK'))
[23.54] PASS t1: [ws_chiuso] A riceve l'audio d'errore (27 pacchetti)
[27.99] PASS t1: [ws_chiuso] A riceve BYE dopo l'audio (remote)
[28.00] PASS t1: [ws_chiuso] priorità dopo Stasis() non eseguita (-)
[31.81] PASS t1f: [fermo] T a circa 3 s dall'ingresso in Stasis (3.00 s)
[37.27] PASS t1f: [fermo] err e BYE (PJSIP/acme-100-00000002 1797475419)
[37.78] PASS t1f: [continue] continue -> 204 (204)
[37.78] PASS t1f: [continue] priorità dopo Stasis() con STASISSTATUS=SUCCESS (PJSIP/acme-100-00000003 SUCCESS 1797475425)
[37.78] PASS t1f: [continue] YGG_FLOW_HANDLED vuota: err (PJSIP/acme-100-00000003 1797475425)
[43.24] PASS t1f: [continue] A riceve BYE
[43.76] PASS t1f: [assente] GET /applications/yggdrasil-heimdall -> 404 (404)
[43.81] PASS t1f: [assente] STASISSTATUS=FAILED subito, poi err (PJSIP/acme-100-00000004 FAILED 1797475431, err dopo 0.05 s)
[49.22] PASS t1f: [assente] A riceve 200 e BYE ((200, 'SIP/2.0 200 OK'))
[50.03] PASS t2: [telefono] StasisStart in yggdrasil-heimdall
[51.03] PASS t2: [telefono] nessun 180 prima di ring ([100])
[51.03] PASS t2: [telefono] POST ring -> 204 (204)
[51.08] PASS t2: [telefono] 180 Ringing ricevuto dopo ring ([(100, False), (180, False)])
[51.08] NOTA t2: [telefono] stato ARI del canale dopo ring: Ring
[52.08] PASS t2: [telefono] answer dopo ring -> 204 (204)
[52.08] PASS t2: [telefono] 200 dopo il 180 ((200, 'SIP/2.0 200 OK'))
[52.09] PASS t2: [telefono] DELETE -> BYE (remote)
[52.59] PASS t2: [trunk] StasisStart in yggdrasil-heimdall
[53.59] PASS t2: [trunk] nessun 180 prima di ring ([100])
[53.59] PASS t2: [trunk] POST ring -> 204 (204)
[53.64] PASS t2: [trunk] 180 Ringing ricevuto dopo ring ([(100, False), (180, False)])
[53.64] NOTA t2: [trunk] stato ARI del canale dopo ring: Ring
[54.64] PASS t2: [trunk] answer dopo ring -> 204 (204)
[54.64] PASS t2: [trunk] 200 dopo il 180 ((200, 'SIP/2.0 200 OK'))
[54.65] PASS t2: [trunk] DELETE -> BYE (remote)
[55.66] PASS t3: variable, variable, continue -> 204 ((204, 204, 204))
[55.66] PASS t3: StasisEnd in yggdrasil-heimdall
[55.66] PASS t3: StasisStart dello stesso canale in yggdrasil-calls con args dial,acme (['dial', 'acme'])
[55.66] PASS t3: StasisEnd prima del nuovo StasisStart
[55.66] PASS t3: g… eseguito dal canale di A (PJSIP/acme-100-00000007 1797475443)
[55.66] PASS t3: variabili di sys_dial sul canale (PJSIP/acme-101, origin=tenant-acme-act_600,g0123456789ab)
[55.67] PASS t3: B riceve l'INVITE dalla gamba del server
[56.18] PASS t3: A riceve 200 alla risposta di B ((200, 'SIP/2.0 200 OK'))
[56.23] PASS t3: sessione del pezzo 4 in conversazione
[61.33] PASS t3: A e B nei due sensi (A->B 99, B->A 100)
[66.16] PASS t3: oltre la rete di sicurezza (8 s) nessuna T e A in linea (T=- ended=False)
[66.16] PASS t3: comando attesa sulla chiamata -> 204/204/204/204 ((204, 204, 204, 204))
[68.96] PASS t3: in attesa B non sente A (0)
[68.97] PASS t3: comando ripresa -> 204 ((204, 204, 204, 204))
[71.77] PASS t3: dopo la ripresa B sente A (100)
[72.32] PASS t3: riaggancio di A arriva a B (remote)
[72.83] NOTA t3: [sparito] risposta del continue verso un exten assente: 204 
[73.83] NOTA t3: [sparito] canale dopo il continue fallito: esiste=False in Stasis=False dialplan=None
[73.83] PASS t3: [sparito] continue accettato (204) ma canale chiuso senza err (exten i assente) (204 esiste=False)
[73.83] PASS t3: [sparito] A riceve un rifiuto, non l'audio d'errore ((603, 'SIP/2.0 603 Decline'))
[74.34] PASS t3: [controllo] DIALPLAN_EXISTS: 1 per g… presente, 0 per assente (1 0)
[74.34] PASS t3: [controllo] continue verso err -> 204 ed err eseguito (PJSIP/acme-100-0000000a 1797475462)
[79.80] PASS t3: [controllo] A riceve 200 e BYE ((200, 'SIP/2.0 200 OK'))
[80.31] PASS t3: [exten i] continue -> 204, i eseguito con INVALID_EXTEN, poi err (204 i=PJSIP/acme-100-0000000b gdeadbeef0000 1797475468 err=PJSIP/acme-100-0000000b 1797475468)
[85.77] PASS t3: [exten i] A riceve 200 (audio d'errore) e BYE ((200, 'SIP/2.0 200 OK'))
[87.58] PASS t4: [rfc4733] play -> 201 (201)
[88.81] PASS t4: [rfc4733] ChannelDtmfReceived durante la riproduzione, digit=5 (('5', 160))
[89.31] NOTA t4: [rfc4733] riproduzione dopo la cifra (ARI non la ferma da sé): 200 playing
[89.31] PASS t4: [rfc4733] la riproduzione continua dopo la cifra (200)
[89.31] PASS t4: [rfc4733] DELETE /playbacks -> 204 (il passo ferma l'audio) (204)
[89.31] PASS t4: [rfc4733] PlaybackFinished dopo lo stop (done)
[90.53] PASS t4: [rfc4733] ChannelDtmfReceived durante l'attesa, digit=7 (7)
[91.05] PASS t4: [rfc4733] ChannelDtmfReceived durante l'attesa, digit=# (#)
[91.58] PASS t4: [rfc4733] ChannelDtmfReceived durante l'attesa, digit=* (*)
[92.32] PASS t4: [rfc4733] due cifre di fila arrivano in ordine (['1', '2'])
[94.18] PASS t4: [info] play -> 201 (201)
[95.18] PASS t4: [info] ChannelDtmfReceived durante la riproduzione, digit=5 (('5', 250))
[95.68] NOTA t4: [info] riproduzione dopo la cifra (ARI non la ferma da sé): 200 playing
[95.68] PASS t4: [info] la riproduzione continua dopo la cifra (200)
[95.68] PASS t4: [info] DELETE /playbacks -> 204 (il passo ferma l'audio) (204)
[95.68] PASS t4: [info] PlaybackFinished dopo lo stop (done)
[96.68] PASS t4: [info] ChannelDtmfReceived durante l'attesa, digit=7 (7)
[97.00] PASS t4: [info] ChannelDtmfReceived durante l'attesa, digit=# (#)
[97.32] PASS t4: [info] ChannelDtmfReceived durante l'attesa, digit=* (*)
[97.98] PASS t4: [info] due cifre di fila arrivano in ordine (['1', '2'])
[99.56] PASS t5: [hangup] cieco: delete, create, addChannel, dial ((204, 200, 204, 204, 204))
[99.56] PASS t5: [hangup] StasisStart del ;2 della consultazione (Local/600@tenant-acme-sys_cmdtr_101-00000003;2)
[99.56] PASS t5: [hangup] args del dialplan generato (['actuator', 'acme', 'f5b600'])
[99.56] PASS t5: [hangup] id del ;2 = id della consultazione + -2 (ygg-cns-1797475486.18-1-2)
[99.56] PASS t5: [hangup] B (chi trasferisce) chiuso
[99.56] PASS t5: [hangup] ring sul ;2 -> 204 (204)
[99.56] PASS t5: [hangup] il ;1 vede RINGING (Dial)
[100.56] NOTA t5: [hangup] RTP verso A prima della risposta del ;2: 0 pacchetti
[100.56] PASS t5: [hangup] rete di sicurezza 60 s sul ;2 -> 204 (204)
[100.56] PASS t5: [hangup] answer del ;2 -> 204 (204)
[100.61] PASS t5: [hangup] il ;1 passa a Up
[100.62] PASS t5: [hangup] play sul ;2 -> 201 (201)
[102.62] PASS t5: [hangup] A (il trasferito) sente l'audio del ;2 (101 pacchetti in 2 s)
[103.44] PASS t5: [hangup] cifra di A arriva al ;2 come ChannelDtmfReceived (9)
[103.44] PASS t5: [hangup] ;2 ancora in Stasis, nessuna T (-)
[103.44] PASS t5: [hangup] il ;1 sparisce dopo il riaggancio del ;2
[104.00] PASS t5: [hangup] A (il trasferito) riceve BYE (remote dopo 0.56 s)
[105.54] PASS t5: [net] cieco: delete, create, addChannel, dial ((204, 200, 204, 204, 204))
[105.54] PASS t5: [net] StasisStart del ;2 della consultazione (Local/600@tenant-acme-sys_cmdtr_101-00000005;2)
[105.54] PASS t5: [net] args del dialplan generato (['actuator', 'acme', 'f5b600'])
[105.54] PASS t5: [net] id del ;2 = id della consultazione + -2 (ygg-cns-1797475492.24-1-2)
[105.54] PASS t5: [net] B (chi trasferisce) chiuso
[105.54] PASS t5: [net] ring sul ;2 -> 204 (204)
[105.54] PASS t5: [net] il ;1 vede RINGING (Dial)
[106.54] NOTA t5: [net] RTP verso A prima della risposta del ;2: 0 pacchetti
[106.55] PASS t5: [net] TIMEOUT(absolute)=4 sul ;2 -> 204 (204)
[110.56] PASS t5: [net] T eseguita dal ;2 a circa 4 s (Local/600@tenant-acme-sys_cmdtr_101-00000005;2 1797475498 4.01 s)
[110.56] PASS t5: [net] err risponde: il ;1 passa a Up
[112.06] PASS t5: [net] A sente l'audio d'errore (51 pacchetti)
[116.02] PASS t5: [net] il ;1 sparisce dopo err
[116.52] PASS t5: [net] A (il trasferito) riceve BYE (remote dopo 9.98 s)
[117.02] fine: 128 PASS, 0 FAIL
```
