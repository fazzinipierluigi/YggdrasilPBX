# Prova ARI dei servizi di chiamata (Fase 2, pezzo 4, Task 1)

Data: 2026-11-24. Spec: `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`.
Piano: `docs/superpowers/plans/2026-11-24-phase2-call-services.md`, Task 1.

## Esito in breve

| Prova | Comportamento | Verdetto |
|---|---|---|
| a | Trasferimento assistito verso il numero del lotto (consultazione in Stasis) | **REALIZZABILE CON AVVERTENZA**: la consultazione deve restare fuori da qualunque bridge |
| b | `TIMEOUT(absolute)` impostato dal dialplan prima di `Stasis()` | **REALIZZABILE** |
| c | REFER cieco e assistito da una conversazione in un bridge `mixing` di ARI | **REALIZZABILE CON AVVERTENZA**: la parte che trasferisce è sostituita da un canale `Local` |
| d | Canali vivi con il solo WebSocket chiuso, ritrovati alla riconnessione | **REALIZZABILE** |

Nessuno dei tre comportamenti a rischio è irrealizzabile: il Task 2 può partire. Nessun risultato
cambia il design della spec; le avvertenze sono vincoli di realizzazione per i Task 2, 5 e 7,
elencati in fondo.

## Ambiente

- Asterisk 22.11.0 del tarball `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`, estratto
  in un container Debian 12 (`DEBIAN_IMAGE` di `asterisk-build/versions.env`) senza rete.
  Configurazione minima come `asterisk_config.rs` (directory, `autoload = yes`, `http.conf`,
  `ari.conf`) più `pjsip.conf` ed `extensions.conf` della prova.
- Tre telefoni senza autenticazione con contatto statico: A = 100 (porta 5071), B = 200 (5072),
  C = 300 (5073). Endpoint con `direct_media = no`, come gli interni generati.
- Dialplan (context `phones`): 200 e 300 con `Dial` nativo; **700** = `Stasis(spike,park)`
  («numero del lotto»); **701** = `Set(TIMEOUT(absolute)=6)` poi `Stasis(spike,abs)`; **702** =
  `Set(TIMEOUT(absolute)=8)` poi `Stasis(spike,park)`; **800** = `Stasis(spike,bridge)`
  (l'app mette A in un bridge `mixing` e chiama B con `POST /channels?app=spike`); **T** registra
  in una variabile globale il canale e l'ora in cui è eseguita.
- Riproduzione: `packaging/test/sipp/spike-services/run.sh [a0 a1 a2 a3 b1 b2 c1 c2 c3 d]`.
  Ogni prova verifica i fatti chiave con una riga `PASS` o `FAIL`; `run.sh` esce con codice 1 se
  c'è almeno un `FAIL` o un'eccezione. Il `docker build` dell'immagine scarica i pacchetti
  Debian: serve la rete, oppure l'immagine `yggdrasil-spike-services:latest` già presente;
  la prova vera e propria gira con `--network none`. Gli esiti completi finiscono in
  `packaging/test/sipp/spike-services/out/`, ignorata da git (`spike.log`, `events.jsonl` con
  ogni evento ARI, `asterisk-full.log` con il traffico SIP). L'estratto delle verifiche è in fondo.
- Le variabili globali `T_HIT` e `AFTER_701` sono riportate a «-» prima di ogni prova, così una
  scadenza di una prova precedente non può far passare la verifica di quella successiva; la
  verifica di `T` controlla anche che il nome del canale in `T_HIT` sia quello della prova.

**Scostamento dal piano: i telefoni non sono scenari SIPp.** Il telefono che fa il trasferimento
assistito tiene due dialoghi con Call-ID diversi e deve scrivere nel `Refer-To` i tag scelti da
Asterisk per il secondo (`Replaces=<call-id>;to-tag=<tag di Asterisk>;from-tag=<tag di A>`).
Uno scenario SIPp lega una chiamata a un solo Call-ID e due istanze separate non si passano il tag
ricevuto. I telefoni sono quindi un UA SIP minimo in Python (`spike.py`, solo libreria standard),
che risponde da sé a INVITE, re-INVITE, NOTIFY e BYE e conta i pacchetti RTP ricevuti. Il driver
ARI è nello stesso file (REST con `urllib`, eventi con `python3-websocket`).

## a. Trasferimento assistito verso il numero del lotto

### a1. Consultazione da sola in Stasis (con musica d'attesa sul canale) — REALIZZABILE

Sequenza:

1. A chiama 200: `PJSIP/100-…02` e `PJSIP/200-…03` in un bridge `basic` (`Dial` nativo).
2. A chiama 700: `StasisStart` di `PJSIP/100-…04`, `args=["park"]`. L'app esegue
   `POST /channels/{id}/answer` e `POST /channels/{id}/moh` (entrambi 204).
3. A manda sul dialogo A-B
   `REFER` con `Refer-To: <sip:700@127.0.0.1:5060?Replaces=<call-id della consultazione>%3Bto-tag%3D<tag di Asterisk>%3Bfrom-tag%3D<tag di A>>`
   → `202`, poi `NOTIFY` «SIP/2.0 100 Trying» e «SIP/2.0 200 OK» (`terminated;reason=noresource`).
4. Eventi ricevuti dall'app, nello stesso istante:
   - `BridgeAttendedTransfer`: `result=Success`, `is_external=false`,
     `destination_type=application`, `destination_application=Stasis`,
     `transferer_first_leg=PJSIP/100-…02`, `transferer_second_leg=PJSIP/100-…04`,
     `transferee=PJSIP/200-…03`, `transferer_first_leg_bridge` = il bridge `basic` A-B;
   - `StasisStart` di **`PJSIP/200-…03` (il canale di B)**, `args=[]`,
     `replace_channel=PJSIP/100-…04` (il canale di consultazione);
   - `StasisEnd` di `PJSIP/100-…04`.
   - Nessun evento `ChannelTransfer`: in Asterisk 22 arriva solo con
     `PJSIP_TRANSFER_HANDLING(ari-only)` sul canale, che sposta all'app la gestione del REFER
     (non provato, non serve).
5. Asterisk chiude con BYE il dialogo di consultazione di A; **il dialogo A-B lo chiude A** (come
   già visto con il REFER cieco nel pezzo 3).
6. Stato finale: nell'app resta **solo il canale di B** (`GET /applications/spike` →
   `channel_ids=[PJSIP/200-…03]`), fuori da ogni bridge, con `dialplan=phones,700,1`: il canale
   reale della chiamata trasferita, non un `Local`.

Musica d'attesa: B riceve 100 pacchetti RTP nella finestra da 4,1 a 6,1 s dopo l'ingresso della
consultazione, cioè circa 3 s dopo il REFER, senza un nuovo `POST /channels/{B}/moh`: la musica
avviata sul canale di consultazione continua sul canale di B. Controllo: un canale in Stasis
risposto senza musica riceve 0 pacchetti (prova b2).

### a3. Come a1, con `TIMEOUT(absolute)=8` sul numero del lotto (702) — REALIZZABILE

Il limite assoluto impostato dal dialplan sul canale di consultazione **passa al canale di B**
con la sostituzione: `GET /channels/{B}/variable?variable=TIMEOUT(absolute)`, letto circa 6 s
dopo l'ingresso della consultazione, → `1.89` s residui; B è chiuso 8,0 s dopo l'ingresso della
consultazione, con `StasisEnd`, ed è il canale di B a eseguire `T`
(`T_HIT='PJSIP/200-00000006 …'`). Il limite non riparte dal trasferimento: vale l'ora
d'ingresso nel lotto.

### a2. Consultazione messa in un bridge `mixing` dell'app — sconsigliato

Stessa sequenza, ma all'ingresso l'app crea un bridge `mixing` (`POST /bridges?type=mixing`), ci
aggiunge la consultazione e avvia la musica sul bridge. Dopo il REFER:

- `StasisStart` di `Local/_attended@transfer-…;2`, `args=[]`,
  `replace_channel=PJSIP/100-…0a`, che entra nel bridge dell'app al posto della consultazione;
- B resta **fuori dall'app**, nel bridge `basic` originale, insieme a `Local/_attended@transfer-…;1`;
- **nessun `BridgeAttendedTransfer`** consegnato all'app.

Il trasferimento riesce (B resta in linea), ma l'app controlla solo un canale `Local`: per
chiudere, spostare o far squillare la chiamata parcheggiata deve passare dal `Local`, e i dati di B
(CallerID, stato) non sono sul canale che tiene. Da qui il vincolo 1.

### a0. Trasferimento cieco verso il numero del lotto (riferimento)

A parla con B (`Dial` nativo) e manda `REFER` con `Refer-To: <sip:702@127.0.0.1:5060>` → 202,
NOTIFY 200. È **il canale di B** a eseguire il dialplan di 702: `StasisStart` di
`PJSIP/200-…01` con `args=["park"]` (gli argomenti del dialplan generato arrivano), limite
assoluto attivo, B chiuso 8,0 s dopo il REFER. Nessun evento
di trasferimento per l'app, che non controllava ancora alcun canale della chiamata.

## b. `TIMEOUT(absolute)` impostato dal dialplan prima di `Stasis()`

### b1. Scadenza con il WebSocket chiuso — REALIZZABILE

1. A chiama 701 (`Set(TIMEOUT(absolute)=6)`, `Stasis(spike,abs)`); `StasisStart` con
   `args=["abs"]`; `POST /channels/{id}/answer`.
2. Il driver chiude il WebSocket subito dopo.
3. A riceve BYE **6,0 s** dopo l'INVITE. `GET /channels` non mostra più il canale.
4. Dopo la scadenza è eseguita l'estensione `T` del context (variabile globale `T_HIT` scritta
   con il nome del canale), mentre la priorità successiva a `Stasis()` non è eseguita
   (`AFTER_701` vuota).

### b2. Annullamento e rinnovo da ARI — REALIZZABILE

1. A chiama 701; `StasisStart`; `answer`.
2. Dopo 2 s: `POST /channels/{id}/variable?variable=TIMEOUT(absolute)&value=0` → 204;
   `GET /channels/{id}/variable?variable=TIMEOUT(absolute)` → `0`.
3. A 12 s dall'ingresso (6 s oltre il limite originale) A è ancora in linea: il limite è
   annullato.
4. `POST /channels/{id}/variable?variable=TIMEOUT(absolute)&value=3` → 204: A riceve BYE 3,0 s
   dopo; con il WebSocket aperto l'app riceve `StasisEnd`; anche qui è eseguita `T`.

Lettura del valore: `GET …/variable?variable=TIMEOUT(absolute)` restituisce i secondi residui
(per esempio `6.996`) oppure `0` se non c'è limite.

## c. Trasferimenti da una conversazione in un bridge `mixing` di ARI

Preparazione comune: A chiama 800; l'app risponde, crea un bridge `mixing`, aggiunge A, poi
`POST /channels?endpoint=PJSIP/200&app=spike&appArgs=leg,<bridge>&originator=<A>`; allo
`StasisStart` di B (`args=["leg","<bridge>"]`) lo aggiunge al bridge. Bridge con
`bridge_class=stasis`, tecnologia `native_rtp`, canali A e B.

### c1. A trasferisce alla cieca verso 300 — REALIZZABILE CON AVVERTENZA

`REFER` con `Refer-To: <sip:300@127.0.0.1:5060>` dal dialogo di A → 202, NOTIFY 200. Eventi:

- `StasisStart` di `Local/300@phones-…;1`, `args=[]`, `replace_channel=PJSIP/100-…` (A);
- `ChannelLeftBridge` di A, `ChannelEnteredBridge` di `Local/300@phones-…;1` nello stesso bridge;
- `BridgeBlindTransfer`: `channel=PJSIP/100-…` (chi trasferisce), `bridge` = il bridge dell'app,
  `result=Success`, `is_external=true`, `context=phones`, `exten=300`,
  `transferee=PJSIP/200-…`, `replace_channel=Local/300@phones-…;1`.

`Local/300@phones-…;2` esegue `Dial(PJSIP/300)`: C squilla e risponde. B resta nel bridge
dell'app e parla con C attraverso il `Local`. A resta in Stasis fuori dal bridge finché non manda
BYE (Asterisk non lo chiude); poi `StasisEnd` di A.

### c3. B (canale creato dall'app) trasferisce alla cieca verso 300 — REALIZZABILE CON AVVERTENZA

Stessi eventi a parti invertite: `StasisStart` di `Local/300@phones-…;1` con
`replace_channel=PJSIP/200-…`, `BridgeBlindTransfer` con `transferee=PJSIP/100-…`. A resta nel
bridge e parla con C.

### c2. A trasferisce in modo assistito verso C — REALIZZABILE CON AVVERTENZA

A chiama 300 (consultazione con `Dial` nativo, bridge `basic`), poi manda sul dialogo A-B un
REFER con `Replaces` della consultazione → 202, NOTIFY 200. Eventi:

- `StasisStart` di `Local/_attended@transfer-…;1`, `args=[]`, `replace_channel=PJSIP/100-…`
  (la prima gamba di A), che entra nel bridge dell'app al posto di A;
- `BridgeAttendedTransfer`: `result=Success`, `is_external=false`, `destination_type=link`,
  `destination_link_first_leg=Local/_attended@transfer-…;1`,
  `destination_link_second_leg=Local/_attended@transfer-…;2`, `transferer_first_leg=PJSIP/100-…`
  (nel bridge dell'app), `transferer_second_leg=PJSIP/100-…` (consultazione),
  `transferee=PJSIP/200-…`, `transfer_target=PJSIP/300-…`, con i due bridge.

Asterisk chiude con BYE la consultazione di A; il dialogo A-B lo chiude A (`StasisEnd`).
Stato finale: bridge dell'app = B + `Local/_attended…;1`; bridge `basic` = C +
`Local/_attended…;2`. B e C parlano.

## d. WebSocket chiuso e riaperto — REALIZZABILE

1. A e B nel bridge `mixing` dell'app (come in c); C chiama 700 e resta da solo in Stasis con
   musica d'attesa.
2. Il driver chiude il WebSocket per 8 s. Durante la chiusura nessun telefono riceve BYE;
   `GET /channels` restituisce gli stessi tre canali, `GET /bridges` lo stesso bridge con A e B,
   `GET /applications/spike` ancora i tre canali e il bridge.
3. Alla riapertura (`/ari/events?app=spike`) non arriva alcun evento di riepilogo (nessuno
   `StasisStart` ripetuto): lo stato va letto con `GET /channels` e `GET /bridges`. Gli eventi
   dei canali già presenti riprendono: `DELETE /channels/{B}` produce `ChannelHangupRequest`,
   `ChannelLeftBridge`, `StasisEnd`, `ChannelDestroyed` sul WebSocket nuovo.

Con il WebSocket chiuso e nessun canale, `GET /applications/spike` risponde senza l'app (b1):
l'app esiste finché ha un WebSocket o dei canali.

## Vincoli per i task successivi

1. **Task 7, consultazione al numero del lotto e chiamata diretta**: il canale resta in Stasis
   **senza bridge**, con la musica d'attesa sul canale (`POST /channels/{id}/moh`). Solo così, al
   trasferimento assistito, è il canale reale della chiamata a entrare nell'app al posto della
   consultazione. Il bridge serve solo alla ripresa.
2. **Task 2 e 7, riconoscere la sostituzione**: il segnale affidabile è `StasisStart` con
   `replace_channel`. Il canale che entra ha `args=[]`: il servizio, il tenant e lo slot vanno
   presi dalla sessione del canale sostituito (`replace_channel.id`), mai dal canale nuovo. Gli
   eventi `BridgeAttendedTransfer` e `BridgeBlindTransfer` sono informativi e non arrivano
   sempre (assenti in a2). `StasisEvent::Transfer { channel, replaced }` si costruisce quindi da
   `StasisStart` con `replace_channel`.
3. **Task 7, conversazione ripresa da uno slot**: dopo un REFER di una delle due parti, il
   bridge dell'app contiene un canale `Local` al posto di chi ha trasferito. Il record della
   conversazione va aggiornato con il canale nuovo e la conversazione resta dell'app; la
   riconciliazione deve accettare canali `Local` nel bridge.
4. **Task 5 e 7, limite assoluto**: `TIMEOUT(absolute)` scritto dal dialplan sopravvive alla
   sostituzione (a3) e scatta con il WebSocket chiuso (b1). Alla scadenza Asterisk esegue
   l'estensione `T` del context del canale, se esiste: il dialplan generato non deve avere `T`
   nei context di parcheggio e paging, altrimenti la chiamata non viene chiusa come chiede la
   spec. Annullare: `TIMEOUT(absolute)=0`; rinnovare: un nuovo valore in secondi da adesso.
5. **Task 14, prova end-to-end**: il trasferimento assistito non si fa con un solo scenario SIPp
   (vedi «Ambiente»). Per la prova di installazione serve un telefono come quello di `spike.py`
   oppure due SIPp coordinati in modalità 3PCC con il passaggio del tag.

## Estratto delle verifiche (esecuzione completa del 2026-11-24)

`packaging/test/sipp/spike-services/run.sh`, codice d'uscita 0. Righe `PASS`/`FAIL` di `out/spike.log`,
tagliate a 200 caratteri; gli id dei canali cambiano a ogni esecuzione.

```text
[   1.14] PASS a0: REFER accettato con 202 (codice 202)
[   1.14] PASS a0: NOTIFY finale «SIP/2.0 200 OK» ('SIP/2.0 200 OK')
[   1.15] PASS a0: il canale di B entra in Stasis con args=["park"] del dialplan (StasisStart channel=PJSIP/200-00000001(1795506737.1) args=['park'])
[   9.08] PASS a0: B chiuso dal limite a circa 8 s dal REFER (8.0 s, chiuso=True)
[  11.19] PASS a1: REFER accettato con 202 (codice 202)
[  11.19] PASS a1: NOTIFY finale «SIP/2.0 200 OK» ('SIP/2.0 200 OK')
[  14.20] PASS a1: StasisStart con replace_channel = canale di consultazione (StasisStart channel=PJSIP/200-00000003(1795506746.3) args=[] replace_channel=PJSIP/100-00000004(1795506746.4))
[  14.20] PASS a1: dialogo di B ancora aperto dopo il trasferimento
[  14.20] PASS a1: il canale che entra è quello di B
[  14.20] PASS a1: StasisStart del canale sostituito con args=[]
[  14.20] PASS a1: canale di B nell'app (app=['1795506746.3'])
[  14.20] PASS a1: canale di B in nessun bridge
[  14.20] PASS a1: BridgeAttendedTransfer con destination_type=application (BridgeAttendedTransfer result=Success is_external=False destination_type=application destination_application=Stasis transfer
[  16.20] PASS a1: B riceve musica d'attesa (> 50 pacchetti RTP in 2 s) senza nuovo POST moh (100 pacchetti, misurati da 4.1 a 6.1 s dall'ingresso della consultazione, circa 3 s dopo il REFER)
[  18.31] PASS a3: REFER accettato con 202 (codice 202)
[  18.31] PASS a3: NOTIFY finale «SIP/2.0 200 OK» ('SIP/2.0 200 OK')
[  21.32] PASS a3: StasisStart con replace_channel = canale di consultazione (StasisStart channel=PJSIP/200-00000006(1795506753.6) args=[] replace_channel=PJSIP/100-00000007(1795506753.7))
[  21.32] PASS a3: dialogo di B ancora aperto dopo il trasferimento
[  21.32] PASS a3: il canale che entra è quello di B
[  21.32] PASS a3: StasisStart del canale sostituito con args=[]
[  21.32] PASS a3: canale di B nell'app (app=['1795506753.6'])
[  21.32] PASS a3: canale di B in nessun bridge
[  21.32] PASS a3: BridgeAttendedTransfer con destination_type=application (BridgeAttendedTransfer result=Success is_external=False destination_type=application destination_application=Stasis transfer
[  23.32] PASS a3: B riceve musica d'attesa (> 50 pacchetti RTP in 2 s) senza nuovo POST moh (100 pacchetti, misurati da 4.1 a 6.1 s dall'ingresso della consultazione, circa 3 s dopo il REFER)
[  23.32] PASS a3: TIMEOUT(absolute) passato al canale di B (residuo 1.89 s)
[  25.23] PASS a3: B chiuso dal limite a circa 8 s dall'ingresso nel lotto (8.0 s, chiuso=True)
[  25.23] PASS a3: estensione T eseguita dal canale di B (T_HIT='PJSIP/200-00000006 1795506761')
[  27.84] PASS a2: REFER accettato con 202 (codice 202)
[  27.84] PASS a2: NOTIFY finale «SIP/2.0 200 OK» ('SIP/2.0 200 OK')
[  30.85] PASS a2: StasisStart con replace_channel = canale di consultazione (StasisStart channel=Local/_attended@transfer-00000001;2(1795506763.14) args=[] replace_channel=PJSIP/100-0000000a(17955067
[  30.85] PASS a2: dialogo di B ancora aperto dopo il trasferimento
[  30.85] PASS a2: entra un Local/_attended, non il canale di B (StasisStart channel=Local/_attended@transfer-00000001;2(1795506763.14) args=[] replace_channel=PJSIP/100-0000000a(1795506762.10))
[  30.85] PASS a2: canale di B fuori dall'app (app=['1795506763.14'])
[  30.85] PASS a2: nessun BridgeAttendedTransfer consegnato all'app
[  37.37] PASS b1: A riceve BYE a circa 6 s con il WebSocket chiuso (6.0 s)
[  37.37] PASS b1: canale sparito da GET /channels
[  37.37] PASS b1: estensione T eseguita da quel canale (T_HIT='PJSIP/100-0000000b 1795506773')
[  37.37] PASS b1: priorità dopo Stasis() non eseguita (AFTER_701='-')
[  39.38] PASS b2: controllo: nessun RTP in Stasis senza musica d'attesa (0 pacchetti)
[  39.88] PASS b2: POST variable TIMEOUT(absolute)=0 accettato (stato 204)
[  39.88] PASS b2: TIMEOUT(absolute) letto come 0 ({'value': '0'})
[  49.88] PASS b2: A ancora in linea a 12 s dall'ingresso (limite di 6 s annullato)
[  52.89] PASS b2: rinnovo a 3 s: A chiuso a circa 3 s (3.0 s)
[  52.89] PASS b2: StasisEnd ricevuto con il WebSocket aperto
[  52.89] PASS b2: estensione T eseguita da quel canale (T_HIT='PJSIP/100-0000000c 1795506789')
[  54.41] PASS c1: A e B nello stesso bridge mixing dell'app
[  54.41] PASS c1: REFER accettato con 202 (codice 202)
[  54.41] PASS c1: NOTIFY finale «SIP/2.0 200 OK» ('SIP/2.0 200 OK')
[  54.41] PASS c1: C squilla e risponde
[  57.42] PASS c1: StasisStart di Local/300@phones;1 con replace_channel = chi trasferisce (StasisStart channel=Local/300@phones-00000002;1(1795506790.19) args=[] replace_channel=PJSIP/100-0000000d(17
[  57.42] PASS c1: BridgeBlindTransfer result=Success sul bridge dell'app (BridgeBlindTransfer channel=PJSIP/100-0000000d(1795506789.17) bridge=ce9178d0-1e3d-4bca-b336-a9c4750f9dfb result=Success is_e
[  57.42] PASS c1: bridge dell'app = altra parte + Local (['PJSIP/200-0000000e', 'Local/300@phones-00000002;1'])
[  57.42] PASS c1: altra parte e C in linea
[  58.93] PASS c2: A e B nello stesso bridge mixing dell'app
[  60.54] PASS c2: REFER accettato con 202 (codice 202)
[  60.54] PASS c2: NOTIFY finale «SIP/2.0 200 OK» ('SIP/2.0 200 OK')
[  63.54] PASS c2: StasisStart di Local/_attended;1 con replace_channel = prima gamba di A (StasisStart channel=Local/_attended@transfer-00000003;1(1795506796.26) args=[] replace_channel=PJSIP/100-000
[  63.54] PASS c2: BridgeAttendedTransfer destination_type=link, transferee B (BridgeAttendedTransfer result=Success is_external=False destination_type=link destination_link_first_leg=Local/_attended@
[  63.54] PASS c2: bridge dell'app = B + Local (['PJSIP/200-00000011', 'Local/_attended@transfer-00000003;1'])
[  63.54] PASS c2: B e C in linea
[  65.06] PASS c3: A e B nello stesso bridge mixing dell'app
[  65.07] PASS c3: REFER accettato con 202 (codice 202)
[  65.07] PASS c3: NOTIFY finale «SIP/2.0 200 OK» ('SIP/2.0 200 OK')
[  65.07] PASS c3: C squilla e risponde
[  68.07] PASS c3: StasisStart di Local/300@phones;1 con replace_channel = chi trasferisce (StasisStart channel=Local/300@phones-00000004;1(1795506801.30) args=[] replace_channel=PJSIP/200-00000015(17
[  68.07] PASS c3: BridgeBlindTransfer result=Success sul bridge dell'app (BridgeBlindTransfer channel=PJSIP/200-00000015(1795506800.29) bridge=514ba118-a9e1-4ef9-bb7d-0bfc4e036da7 result=Success is_e
[  68.07] PASS c3: bridge dell'app = altra parte + Local (['PJSIP/100-00000014', 'Local/300@phones-00000004;1'])
[  68.07] PASS c3: altra parte e C in linea
[  69.59] PASS d: A e B nello stesso bridge mixing dell'app
[  78.60] PASS d: nessun BYE ai telefoni con il WebSocket chiuso
[  79.60] PASS d: stessi canali in GET /channels prima, durante e dopo ([['1795506805.33', '1795506805.34', '1795506806.35'], ['1795506805.33', '1795506805.34', '1795506806.35'], ['1795506805.33', '17
[  79.60] PASS d: stesso bridge con A e B in GET /bridges ([('1e228ef8-b40a-4b0f-9900-83ecbf526ceb', ('1795506805.33', '1795506805.34'))])
[  79.60] PASS d: GET /applications/spike conserva i canali ([['1795506805.33', '1795506805.34', '1795506806.35'], ['1795506805.33', '1795506805.34', '1795506806.35'], ['1795506805.33', '1795506805.34
[  79.60] PASS d: nessuno StasisStart ripetuto alla riconnessione
[  79.61] PASS d: eventi ripresi sul WebSocket nuovo (StasisEnd di B dopo DELETE)
[  80.11] fine: 75 PASS, 0 FAIL
```
