# Prova dei comandi sulle chiamate (Fase 4, pezzo 5, Task 1)

Data: 2026-12-10. Spec: `docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md` (§17).
Piano: `docs/superpowers/plans/2026-12-10-phase4-call-commands.md`, Task 1. Decisione: ADR-0006
(sopra ADR-0005). Modello: la prova del pezzo 4,
`docs/progress/tasks/2026-12-10-prova-stasis-chiamate.md`.

## Esito in breve

| | Comportamento | Verdetto |
|---|---|---|
| V1 | Originate di `Local/{A}@sys_c2cring/n` verso l'app | **REALIZZABILE CON AVVERTENZA**: serve `formats=alaw,ulaw` |
| V2 | Tono di chiamata verso un canale già risposto; 183 con audio | **IRREALIZZABILE** (tono): ripiego del §17, precisato; l'audio del 183 passa |
| V3 | Spostamento fra bridge `mixing` e `holding`, musica sul bridge | **REALIZZABILE CON AVVERTENZA**: fermare la musica prima di togliere `T` |
| V4 | Evento utente ARI `YggStep` | **REALIZZABILE CON AVVERTENZA**: 422 se `source` non esiste più |
| V5 | `BRIDGEPEER` del `;2` della gamba | **REALIZZABILE CON AVVERTENZA**: non è vuoto mentre squilla |
| V6 | Consultazione, completamento, annullamento | **REALIZZABILE** |
| V7 | `DELETE` del `;1` con il chiamato in conversazione | **REALIZZABILE** |
| V8 | `DIALPLAN_EXISTS` con `include` e pattern; `Hangup(1)` | **REALIZZABILE** |
| V9 | Sequenze ARI delle dieci scene | **REALIZZABILE**: fixture registrate |

V6 e V7, le due voci senza ripiego, sono riuscite: nessuna pausa. L'unico ripiego applicato è
quello di V2, con due precisazioni (stringa del tono e stop al `PROGRESS`). Le avvertenze sono
vincoli di realizzazione, applicati alla spec (note datate in §6.1, §7.1, §8.2, §8.3, §8.4,
§10.3, §17), ad ADR-0006 e ai Task 2, 4, 5, 6, 7 e 9 del piano.

## Verifica dei prefissi (Step 1)

Grep sul generatore (`crates/yggdrasil-telephony/src/config_gen*.rs`): ogni context costruito
da un nome scelto dall'utente ha un prefisso di tipo fisso dopo `tenant-{slug}-`: `ivr_`, `rg_`,
`rga_`, `snd_`, `q_`, `qa_`, `fm_`, `fma_`, `sch_`, `in_`, `out_`, `cos_`, `conf_`, `park_`,
`page_`, `pga_`, `sf_`, `sfs_`, `sfi_`, `sfn_`, `desk_`, `mob_`, `as_`, `vm_`. I context `sys_`
sono solo nomi fissi del generatore (`sys_dial`, `sys_dleg`, `sys_internal`, `sys_hangup`,
`sys_secure`, `sys_codes`, `sys_svc*`, `sys_vm*`, `sys_rec*` di `config_gen_recording.rs` con
nomi interni, ecc.). Lo slug del tenant (`TenantSlug::parse`) ammette solo `[a-z0-9-]`, senza
`_`: nessun tenant può produrre `tenant-x-sys_…` per un altro. I nomi troppo lunghi
(`context_name`, oltre 79 caratteri) tengono il prefisso del nome intero. **Esito**: nessun
context generato da un nome dell'utente comincia con `sys_`.

## Ambiente

- Asterisk 22.11.0 del tarball `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`,
  estratto in un container Debian 12 (`DEBIAN_IMAGE`) senza rete, nominato
  `yggdrasil-spike-call-commands-<PID>` e tolto alla fine (`--rm`). Configurazione come la prova
  del pezzo 4 (`inside.sh` identico): directory, `autoload = yes`, ARI con
  `channelvars = CHANNEL(linkedid)`, `features.conf` del prodotto, musica d'attesa `default`,
  **nessun `indications.conf`** (come il prodotto: nessun file del generatore lo scrive).
- Telefoni del tenant `acme` (UA SIP minimo in Python): A = `acme-100` «Mario» (5071),
  B = `acme-101` «Luigi» (5072), C = `acme-102` «Anna» (5073); trunk `acme-prov` su
  `127.0.0.2:5074`. Ogni telefono manda RTP A-law con un byte suo (A `0x9a`, B `0x9b`,
  C `0x9c`, trunk `0x9d`): chi riceve conta i pacchetti per byte e sa **chi** sente, non solo
  se arriva audio. Endpoint `allow = alaw` come il prodotto (`alaw,ulaw`).
- Dialplan scritto a mano (`extensions.conf`): `sys_dial` e `sys_dleg` del pezzo 4 (senza
  l'interruttore `SPIKE_PLAIN`), `Hangup(${YGG_DIALCAUSE})` dopo i `Gosub`; interni 100
  (classe: tutte le rotte, `plan.outgoing` = `tenant-acme`), 101 (classe «interni» senza rotte,
  `tenant-acme-cos_interni`, casella vocale dopo 6 s), 102; ring group 600 (101 e 102);
  610 = 101 più il cellulare `0612345679` (`Local` verso `tenant-acme-mob_101`); rotta `_0X.`
  sul trunk. I context del §6.2: `sys_cmd_{100,101,102}`, `sys_cmdtr_{100,101}`,
  `sys_cmdas_{100,101}` e `sys_c2cring` (100 e 101), con i passi e l'ordine della spec.
- Driver `spike.py`: fa la parte dell'applicazione `yggdrasil-calls` (sessioni del pezzo 4,
  click-to-call del §7.1, comandi del §8 chiamati dalle prove, `addChannel` riprovato sul 422
  fino a 20 volte ogni 50 ms, tono del ripiego di V2); un secondo WebSocket
  `app=yggdrasil&subscribeAll=true`, come `run_events`, registra le fixture.
- Riproduzione: `packaging/test/sipp/spike-call-commands/run.sh [v1 v4 v5 v8 v2 v3 v6 v7 fx]`
  (circa 5 minuti tutte). Esiti in `packaging/test/sipp/spike-call-commands/out/` (ignorata da
  git): `spike.log`, `asterisk-full.log` con il traffico SIP, `fixtures/`.

Ultimo giro completo: **156 PASS, 0 FAIL**. I comportamenti di Asterisk diversi dall'atteso
della spec (V2) sono verificati come tali («V2 IRREALIZZABILE: nessun tono…»), come il pezzo 4
fece per V10.

## V1 — originate della gamba d'anello — REALIZZABILE CON AVVERTENZA

`POST /channels?endpoint=Local/100@tenant-acme-sys_c2cring/n&app=yggdrasil-calls&appArgs=c2c,acme&channelId=ygg-c2c-{k}&otherChannelId=ygg-c2c-{k}-2&callerId=101&timeout=30`
con corpo `{"variables":{"_YGG_C2C_TO":"101"}}` → 200.
- Nomi `Local/100@tenant-acme-sys_c2cring-00000000;1` (id `ygg-c2c-{k}`) e `;2`
  (`ygg-c2c-{k}-2`).
- Il telefono di A riceve l'INVITE con `From: <sip:101@…>`: vede il numero che sta per
  chiamare. Il ripiego `Set(CALLERID(num)=…)` non serve.
- `YGG_C2C_TO` letta sul `;2` (e anche sul `;1`, dove la variabile è scritta).
- `linkedid` = `ygg-c2c-{k}` su `;1`, `;2` e sul telefono di A; anche la gamba verso D
  (`originator=ygg-c2c-{k}`) ha quel `linkedid`.
- Nessuno `StasisStart` prima della risposta; con A che risponde dopo 2 s lo `StasisStart` del
  `;1` arriva a 2,0 s, `args=["c2c","acme"]`, stato `Up`.
- La gamba verso D (`Local/101@tenant-acme-sys_cmdas_100/n`) fa squillare B con
  `From: "Mario" <sip:100@…>`: `sys_cmdas_` dà l'identità dell'interno.
- A non risponde: dopo **30,0 s** `ChannelDestroyed` del `;1` (causa 19 «User alerting, no
  answer») consegnato all'app `yggdrasil-calls`, insieme a `ChannelStateChange`,
  `ChannelDialplan`, `Dial`, `ChannelHangupRequest`; nessuno `StasisStart`; A riceve CANCEL;
  nessun canale rimasto. I ripieghi «aspetta `Up`» e «chiudi dopo `timeout` + 5 s» non servono.
- **Avvertenza**: senza `formats` e senza `originator` Asterisk crea il `Local` in
  **`slin192`**. La voce del click-to-call passa ricampionata e **attenuata di 6 dB nei due
  sensi** per tutta la chiamata (T→A 100 pacchetti tutti col byte dimezzato `0xed` al posto di
  `0x9d`, A→T idem). Con `formats=alaw` (o `alaw,ulaw`) il `;1` è `(alaw)` e la voce passa
  intatta (100/99 pacchetti col byte originale). La gamba verso D eredita il formato con
  `originator`. Vincolo: originate con `formats=alaw,ulaw`.

## V2 — tono di chiamata verso un lato già risposto — IRREALIZZABILE (ripiego applicato)

- Click-to-call, A risposto, B squilla (180): **0 pacchetti** ad A in 2 s. Cieco del chiamato,
  T = chi chiama (PJSIP nel bridge), C squilla: **0 pacchetti** ad A. Asterisk non genera il
  tono: `indications.c: Can't find indications config file indications.conf`, e il prodotto
  non lo scrive.
- `POST /channels/{id}/play?media=tone:ring` → 201 ma **0 pacchetti** (nessuna zona).
- `media=tone:425/1000,0/4000` (lo squillo italiano scritto per esteso) → 201 e **100
  pacchetti in 2 s** ad A (sul `;1` d'anello: passa da `;1`/`;2` al telefono); 76 in 1,5 s su
  T = chi chiama nel bridge. `DELETE /playbacks/{id}` → 204; dopo lo stop A e C si sentono nei
  due sensi (100/100).
- 183 con audio: l'evento `Dial` della gamba con `dialstatus=PROGRESS` arriva sul WebSocket
  dell'app (sequenza `RINGING`, `PROGRESS`, `ANSWER`). Fermando il tono al `PROGRESS`, A sente
  l'audio del trunk (75 pacchetti in 1,5 s). Nel cieco di chi chiama (T = `;1` della gamba)
  l'audio del 183 arriva a B attraverso `;1`/`;2` (75 in 1,5 s).
- **Ripiego precisato** (spec §7.1 passo 5, §8.3, §8.4): il server suona
  `tone:425/1000,0/4000` sul canale del lato risposto con un id di playback suo e lo ferma al
  primo `Dial` della gamba con `PROGRESS` o `ANSWER`, o alla sua fine. Il tono parte **prima**
  del `dial`: nel primo giro il driver lo avviava dopo, e con un 183 immediato il `PROGRESS`
  arrivava prima che il tono esistesse, quindi il tono non si fermava e copriva l'audio del
  trunk (0 pacchetti di voce a B). Il limite scritto nel §17 («l'audio prima della risposta si
  perde») non c'è.

## V3 — attesa fra `mixing` e `holding` — REALIZZABILE CON AVVERTENZA

Bridge `ygg-hold-{uid}`: `type=holding`, `class=stasis`, `technology=holding_bridge`.
`removeChannel` dal principale, `addChannel` nel bridge d'attesa, `POST /bridges/{id}/moh`,
marcatore: tutti 204.

| | T = chi chiama (`PJSIP`) | T = `;1` della gamba |
|---|---|---|
| T riceve la musica (pacchetti in 2 s) | 100 | 100 (attraverso `;1`/`;2`) |
| A, solo nel bridge principale, riceve | — | 0 pacchetti in 1 s |
| chi agisce sente T | 0 | 0 |
| T sente chi agisce | 0 | 0 |
| dopo la ripresa, nei due sensi | 100 / 100 | 100 / 100 |

**Avvertenza**: `DELETE /bridges/{hold}/moh` dopo aver tolto T (bridge d'attesa vuoto) risponde
**409** «Bridge isn't playing music»: Asterisk ferma la musica da sé. Con lo stop **prima** di
`removeChannel` tutto risponde 204. Il bridge d'attesa si riusa per una seconda attesa (musica
ripartita con 204).

## V4 — evento utente ARI — REALIZZABILE CON AVVERTENZA

`POST /ari/events/user/YggStep?application=yggdrasil&source=channel:{id}` con corpo
`{"variables":{"kind":"api_hold","party":"101"}}` → 204. Sul WebSocket `subscribeAll` di
`yggdrasil`:

```json
{"type":"ChannelUserevent","eventname":"YggStep",
 "userevent":{"kind":"api_hold","party":"101","eventname":"YggStep"},
 "channel":{"id":"1796865833.9","name":"PJSIP/acme-100-…","state":"Up", …,
            "channelvars":{"CHANNEL(linkedid)":"1796865833.9"}},
 "application":"yggdrasil"}
```

La forma è quella di `UserEvent(YggStep,…)` del dialplan (anche lì `userevent` contiene
`eventname`, fixture del pezzo 4). L'app `yggdrasil-calls` non lo riceve. `source` = il `;1`
della gamba → stesso `linkedid` della chiamata. **Avvertenza**: `source` di un canale che non
esiste → **422** «Event source was not found». Succede davvero nel click-to-call verso un numero
senza strada: il `;2` chiude con `Hangup(1)` in pochi millisecondi e il marcatore
`click_to_call`, scritto subito dopo l'originate, trova il `;1` già sparito (3 casi su 3 in V8).
Quando il `;1` esiste (squillo dell'interno) il marcatore risponde 204 anche se il `;1` non è
ancora in Stasis.

## V5 — `BRIDGEPEER` — REALIZZABILE CON AVVERTENZA

| Caso | `BRIDGEPEER` del `;2` | Risoluzione |
|---|---|---|
| interno, risposto | `PJSIP/acme-101-…` | 1 passo |
| ring group «tutti», B risponde | `Local/m1@tenant-acme-rg_commerciale-…;1` | `;1` della gamba → `Local/m1…;1` → `PJSIP/acme-101-…` |
| cellulare (610, risponde il trunk) | `Local/0612345679@tenant-acme-mob_101-…;1` | regola 4 al secondo passo |
| click-to-call, `;2` d'anello | `PJSIP/acme-100-…` | — |
| click-to-call, `;2` verso D | `PJSIP/acme-101-…` | — |
| REFER del chiamato, C squilla | variabile assente (`GET` → 404) | vuoto |
| REFER del chiamato, C risponde | `PJSIP/acme-102-…` | 1 passo |

**Avvertenza**: mentre la gamba squilla il `;2` **non** ha `BRIDGEPEER` vuoto ma
`PJSIP/acme-100-…`, lo stesso valore del `;1`: il `Local` copia al `;2`, alla chiamata, le
variabili del `;1`, che è già nel bridge del server con chi chiama. Senza correzione il lato
della gamba che squilla risulterebbe dell'interno di chi chiama. Regola aggiunta al §6.1: un
`BRIDGEPEER` che nomina un canale della stessa sessione o un canale che non esiste più vale come
vuoto, e così il 404 di una variabile mai scritta.

## V6 — consultazione — REALIZZABILE

A → 101 (pezzo 4), assistito per conto di 101 verso 102: A va nel bridge d'attesa con la musica;
`ygg-cns-{uid}-1` (`Local/102@tenant-acme-sys_cmdas_101/n`, `originator` e `caller` = il `;1`
della gamba di B) → create 200, `addChannel` 204, `dial` 204. C riceve
`From: "Luigi" <sip:101@…>`. Bridge principale: gamba di B e consultazione.

| | completamento | annullamento |
|---|---|---|
| B ↔ C durante la consultazione | 100 / 100 | 100 / 100 |
| A in attesa sentito da C / da B | 0 / 0 | 0 / 0 |
| comandi | 6 × 204 | 5 × 204 |
| chi riceve BYE | B (`;1` chiuso) | C (consultazione chiusa) |
| dopo, nei due sensi | A ↔ C 100 / 100 | A ↔ B 100 / 100 |
| canali rimasti alla fine | nessuno | nessuno |

## V7 — chiusura del `;1` — REALIZZABILE

`DELETE /channels/ygg-leg-{uid}?reason=normal` con B in conversazione → 204; B riceve BYE
(dal PBX); `;1` e `;2` spariti; il bridge principale ha solo A; A è ancora in
`Stasis(yggdrasil-calls,dial,acme)` (`app_name=Stasis`); nessuno `StasisEnd` di A; A non riceve
BYE. È il primo passo del cieco del chiamato (§8.3).

## V8 — `DIALPLAN_EXISTS` e `Hangup(1)` — REALIZZABILE

| A | D | Strada | Esito |
|---|---|---|---|
| 100 | `0612345678` | `_0X.` di `out_1` via `include => tenant-acme` | A squilla |
| 100 | `102` | `sys_internal` via `include` | A squilla |
| 100 | `999` | nessuna | nessuno squillo, `;1` distrutto con causa 1 |
| 101 | `0612345678` | classe `cos_interni` senza rotte | nessuno squillo, causa 1 |
| 100 | `abc` | vuoto dopo `FILTER` | nessuno squillo, causa 1 |

L'originate risponde 200 in tutti i casi (il canale nasce, poi il `;2` chiude): la v1 deve
comunque rispondere 202 e lasciare l'esito agli eventi (spec §7.2).

## V9 — fixture — REALIZZABILE

Dieci scene registrate dal WebSocket `app=yggdrasil&subscribeAll=true` in
`crates/yggdrasil-server/tests/fixtures/cdr/commands/<scena>.jsonl`, un evento ARI per riga come
arriva. Tolte le `ChannelVarset` di `RTPAUDIOQOS*` (statistiche RTP) e di `SIPDOMAIN` (l'unico
indirizzo IP, `127.0.0.1`, della rete di prova): nelle fixture non c'è alcun indirizzo IP;
`asterisk_id` è `00:00:00:00:00:00`. I marcatori sono eventi utente ARI scritti dal driver come
dal server.

| Scena | Cosa | Righe | Marcatori |
|---|---|---|---|
| `c2c_external_answered` | A=100 → `0612345678`, A risponde, il trunk risponde, 2 s, A riaggancia | 215 | `click_to_call` (100), `outbound_route` |
| `c2c_internal_answered` | A=100 → 101, B risponde, 2 s, A riaggancia | 210 | `click_to_call` (100) |
| `c2c_extension_no_answer` | A=100 non risponde per 30 s | 65 | `click_to_call` (100) |
| `c2c_no_route` | A=100 → `999`: nessuno squillo | 22 | **nessuno** (422) |
| `c2c_destination_busy` | A risponde, C (102) occupato: il server chiude il `;1` | 181 | `click_to_call` (100) |
| `api_hold_resume` | A → 101, attesa e ripresa per conto di 101 | 149 | `api_hold`, `api_resume` (101) |
| `api_blind_by_callee` | A → 101, cieco per conto di 101 verso 102, C risponde | 241 | `api_transfer` (101, blind) |
| `api_blind_by_caller` | A → 101, cieco per conto di 100 verso 102, C risponde | 242 | `api_transfer` (100, blind) |
| `api_attended_complete` | A → 101, assistito di 101 verso 102, completato | 262 | `api_hold`, `api_resume`, `api_transfer` (101, attended) |
| `api_attended_cancel` | come sopra, annullato | 258 | `api_hold`, `api_resume` (101) |

Forma vista dal registro (per il Task 5):
- click-to-call: `Dial` con `caller` = `Local/100@tenant-acme-sys_c2cring-…;2` e `peer` =
  `PJSIP/acme-100-…` (`RINGING`, `ANSWER`, oppure `CANCEL` dopo 30 s); poi la gamba
  `Local/{D}@tenant-acme-sys_cmdas_100-…;2` con il `Dial` verso il destinatario (`BUSY` nella
  scena occupato); il canale del telefono chiamato ha come exten il numero composto. Il
  marcatore `click_to_call` ha come canale il `;1` d'anello e può arrivare prima o dopo il
  primo `Dial` d'anello.
- `c2c_no_route`: solo il `;1` e il `;2` di `sys_c2cring` (exten `100`), `ChannelVarset` di
  `_YGG_C2C_TO`/`YGG_C2C_TO` = `999`, `Hangup` e `ChannelDestroyed` con causa 1; nessun `Dial`,
  nessun marcatore.
- cieco: `Dial` con `caller` = `Local/102@tenant-acme-sys_cmdtr_{n}-…;2`; il marcatore
  `api_transfer` arriva dopo il `dial` (nel cieco di chi chiama anche dopo il `RINGING`).
- assistito: `Dial` con `caller` = `Local/102@tenant-acme-sys_cmdas_101-…;2`; marcatori
  `api_hold`/`api_resume` con canale il lato di chi agisce (o `T` al completamento).
- In più: `PlaybackStarted`/`PlaybackContinuing`/`PlaybackFinished` del tono (ripiego di V2),
  `BridgeCreated`/`ChannelEnteredBridge` del bridge `ygg-hold-*` (`bridge_type: holding`).

## Vincoli per i task successivi

1. **Task 2 (dialplan)**: i context del §6.2 come scritti; nessun ripiego. `DIALPLAN_EXISTS`
   con `include` e pattern provato; `sys_cmdas_` dà l'identità con `CALLERID(num)` e
   `CALLERID(name)`.
2. **Task 4 (ARI)**: `AppOriginate` con in più `formats: Option<String>` (query `formats`), per
   l'originate della gamba d'anello con `alaw,ulaw`. `user_event` risponde 204, 422 se `source`
   non esiste più. `play` e `stop_playback` di `ServicesAri` bastano per il tono.
3. **Task 5 (storico ed eventi)**: le fixture del §10.3; click-to-call senza marcatore nella
   scena senza strada (riconoscerlo da `sys_c2cring`); playback e bridge `holding` da ignorare;
   `userevent` del server con anche `eventname`.
4. **Task 6 (macchina a stati)**: azioni del tono (avvio **prima** del `dial`, stop al
   `PROGRESS`/`ANSWER` o alla fine della gamba, passaggio a `T` con il completamento mentre la
   consultazione squilla); `StopHoldMusic` prima di `MoveToMain`; marcatore del click-to-call
   fallito non è un errore.
5. **Task 7 (runner)**: `resolve_party` con la regola in più di V5 (canale della sessione o
   sparito, 404 = vuoto); `addChannel` riprovato sul 422; 409 di `stop_bridge_moh` e 404 di
   `stop_playback` trattati come riusciti; 422 del marcatore `click_to_call` ignorato;
   originate con `formats=alaw,ulaw`.
6. **Task 9 (f4e)**: nessun caso tolto; dove si controlla il tono, si contano i pacchetti RTP
   verso il telefono risposto (il tono lo suona il server).

## Registro della prova (estratto)

```
v1: PASS il telefono vede callerId = D nel From (<sip:101@127.0.0.1>…)
v1: PASS StasisStart del ;1 con args c2c,acme dopo la risposta (dopo 2.0 s)
v1: PASS ChannelDestroyed del ;1 consegnato all'app (dopo 30.0 s causa 19 User alerting, no answer)
v4: PASS variabili in userevent, con eventname come UserEvent() del dialplan
v4: NOTA source di un canale inesistente: 422
v5: PASS interno: mentre squilla il ;2 ha il BRIDGEPEER del ;1 ('PJSIP/acme-100-…' / ;1 'PJSIP/acme-100-…')
v5: PASS ring group: catena fino a PJSIP/acme-101 in al più 4 passi
v8: PASS numero senza strada: nessuno squillo, il ;1 sparisce (causa 1 Unallocated (unassigned) number)
v8: NOTA numero senza strada: originate e marcatore: 200 / 422
v2: PASS V2 IRREALIZZABILE: nessun tono di Asterisk ad A mentre D squilla (0; il prodotto non ha indications.conf)
v2: PASS tone:ring senza indications.conf: 201 ma nessun tono (201 0)
v2: PASS ripiego tone:425/1000,0/4000 sul ;1 d'anello: 201, A riceve il tono (201 100)
v2: PASS click-to-call: dopo lo stop del tono A sente l'audio del 183 (voce di T 75)
v2: NOTA formato del ;1 d'anello senza formats: '(slin192)'
v2: NOTA formats=alaw: formato del ;1 e voce intatta T->A / A->T: '(alaw)' 100 / 99
v3: PASS T=;1 della gamba: B riceve la musica attraverso ;1/;2 (100)
v3: PASS dopo la ripresa: audio nei due sensi (A->B 100, B->A 100)
v6: PASS [complete] A e C nei due sensi (A->C 100, C->A 100)
v6: PASS [cancel] A e B nei due sensi (A->B 100, B->A 100)
v7: PASS chi chiama ancora in Stasis; nessun StasisEnd di chi chiama; A non riceve BYE
fx: 40 PASS (10 scene × riuscita, nessuna sessione, nessun canale, nessun bridge)
fine: 156 PASS, 0 FAIL
```
