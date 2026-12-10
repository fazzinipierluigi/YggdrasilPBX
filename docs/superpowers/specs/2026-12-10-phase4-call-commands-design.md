# Comandi sulle chiamate (Fase 4, pezzo 5) — spec

Data: 2026-12-10. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 5 — Comandi sulle chiamate». Si costruisce sul modello del pezzo 4 (ADR-0005, spec
`docs/superpowers/specs/2026-12-10-phase4-stasis-calls-design.md`, d'ora in poi «spec del pezzo
4»). Decisione nuova: **ADR-0006** in `docs/progress/DECISIONS.md`. Parte da `develop` dopo il
merge del pezzo 4 (`feat/phase4-stasis`, già in `develop`) e dopo i commit di questa spec e del
suo piano; branch `feat/phase4-call-commands`. Seed delle ACL **11**, nessuna migrazione degli
utenti, nessuna collezione nuova. Sezione di prova **f4e**.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
progettista, segnate **[scelta mia]** e raccolte in fondo nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

La Fase 4 promette a uno sviluppatore che in un pomeriggio, dal suo CRM, fa click-to-call, mette
in attesa e trasferisce, anche una chiamata fatta dal telefono (uscita della fase, punto 4). Il
pezzo 4 ha portato ogni chiamata di un interno in un bridge del server (`ygg-call-{uniqueid}`),
con il `CallRegistry` in sola lettura. Questo pezzo dà i comandi: il server agisce sulle due
parti del suo bridge, e la Web CTI (pezzo 11) e i token personali (pezzo 10) useranno gli stessi
servizi.

Successo: un'applicazione con il solo permesso `CallControl: Scrittura` (più quelli di lettura
che le servono) fa squillare l'interno 156, che risponde e parla con un numero esterno; mette in
attesa il numero esterno e lo riprende; lo trasferisce alla cieca a 157; su una chiamata fatta
dal telefono da 157 a 158 fa un trasferimento assistito da 158 a 156; chiude una chiamata. Il
client WebSocket vede `call.held`, `call.resumed`, `call.transferred` e `call.ended` con lo
stesso `id` della chiamata, e lo storico ha i passi giusti.

## 2. Obiettivi

1. **Click-to-call**: squilla prima l'interno (i suoi telefoni e la postazione che occupa), poi
   parte la chiamata al numero come se la componesse l'interno, con la sua classe di servizio, il
   suo CallerID in uscita e le regole delle rotte che guardano chi chiama.
2. **Riaggancio** di una chiamata controllabile, anche mentre squilla.
3. **Attesa e ripresa**: la parte opposta a chi agisce sente la musica d'attesa; le due parti non
   si sentono.
4. **Trasferimento cieco e assistito** (con completamento e annullamento) su ogni chiamata
   controllabile, fatta dal telefono o dal click-to-call, chiunque agisca dei due interni.
5. **Permesso nuovo** `CallControl` («Controllo delle chiamate»), seed 11.
6. **Rotte v1** con le convenzioni della fase, OpenAPI, test d'inventario; audit di ogni comando.
7. **Eventi e storico**: i comandi compaiono negli eventi `call.*` del pezzo 3 (nessun tipo
   nuovo) e nello storico (passi `click_to_call` e `transfer`).
8. **Prova end-to-end** `f4e` su debian-12 e alpine-3.22; le 16x e la f4d restano verdi.

## 3. Non obiettivi (questo pezzo)

- **Token personali** (pezzo 10) e **Web CTI** (pezzo 11): il servizio prevede già l'ambito
  «solo il proprio interno» (§9.2), ma nessuna rotta v1 lo usa ancora.
- **Viste nel pannello e nella TUI per i comandi** **[scelta mia]**: i comandi dell'utente sono
  il prodotto del pezzo 11 (Web CTI) e quelli dell'operatore della Fase 7 (console). Pannello e
  TUI mostrano il modulo nuovo nei ruoli e nelle applicazioni, perché il catalogo si genera da
  `Module::ALL`.
- **Chiamate non controllabili**: quelle servite dal ripiego del pezzo 4 (`Dial()` classico), le
  code (`Queue()`), i servizi (`yggdrasil-services`, `yggdrasil-record`). Un comando risponde
  409 `call_not_controllable`.
- **Conferenza a tre** durante una consultazione, **parcheggio** dall'API, **risposta
  automatica** del telefono nel click-to-call (header `Call-Info`/`Alert-Info`), **tono
  d'occupato** prima della chiusura: backlog della Fase 11.
- **Restrizione di un'applicazione a un sottoinsieme di interni** **[scelta mia]**: i permessi
  restano per modulo e livello (pezzo 2); un'applicazione con `CallControl: Scrittura` agisce su
  tutti gli interni del tenant. Un ambito per interni è un'aggiunta compatibile per la Fase 11.
- **Trasferimenti dal telefono** (REFER): restano di Asterisk come nel pezzo 4 (§11.4).

## 4. Anti-obiettivi

- Un comando che tocca una chiamata di un altro tenant, o che rivela che esiste (404 uguale per
  «non esiste» e «di un altro tenant»).
- Un'applicazione senza `CallControl: Scrittura` che avvia, chiude o sposta una chiamata.
- Un click-to-call che esce con una classe, un CallerID o regole diverse da quelle che avrebbe la
  stessa chiamata fatta dal telefono dell'interno.
- Una parte in attesa che sente l'altra, o che l'altra sente.
- Un comando che lascia un canale o un bridge del server orfano, o che manda chi chiama di nuovo
  nel dialplan dopo una conversazione (un `continue` dopo la risposta richiamerebbe il membro
  successivo di un ring group, spec del pezzo 4 §8.2).
- Un comando che cambia una chiamata non controllabile in modo parziale.
- Numeri di telefono nei log del server o nei dettagli dell'audit.

## 5. Stato attuale (dal codice del pezzo 4)

- **Sessione** (`crates/yggdrasil-server/src/calls/session.rs`): macchina pura con stati
  `Idle`, `Guarding`, `Checking`, `Ringing`, `Talking`, `Resulting`, `Abandoned`, `Closed`; due
  parti, `caller` (il canale di chi chiama, fermo in `sys_dial` dentro Stasis) e `leg` (il `;1`
  della gamba `ygg-leg-{uniqueid}`); azioni a passi e lotti di chiusura (`Action::Close`), con il
  contratto del runner scritto in testa al modulo.
- **Runner** (`calls/runner.rs`): esegue le azioni con `ServicesAri`, `continue_caller` con
  l'ultima risorsa della guardia riarmata, `addChannel` riprovato sul 422, `recheck` alla
  riconnessione.
- **Dispatcher** (`calls/mod.rs`): `run_calls`, una sessione per canale di chi chiama, gamba
  legata prima di crearla, `Transfer` alla sessione del canale sostituito,
  `CallRegistry` (`calls_of`, `by_linkedid`, chiave il bridge) in `ServicesShared` con
  `register` alla risposta e `unregister` alla fine.
- **Riconciliazione** (`calls/reconcile.rs`): a ogni `Connected`, i casi del §8.4 della spec del
  pezzo 4.
- **ARI** (`yggdrasil-ari`, `ServicesAri`): `create_channel`, `dial`, `originate_to_app`
  (`AppOriginate` con `channel_id`, `originator`, `caller_id`, `timeout_s`, `variables`, senza
  `otherChannelId`), `create_bridge` con il tipo, `add_to_bridge`, `remove_from_bridge`,
  `start_bridge_moh`, `stop_bridge_moh`, `mute`, `get_variable`, `set_variable`,
  `continue_in_dialplan`, `hangup`. Nessun `POST /events/user/{eventName}`.
- **Dialplan** (`yggdrasil-telephony`): `phone_steps` (telefoni e postazione di un interno, mai il
  follow-me), `caller_profile` (CallerID, `YGG_OUT_CID`, `YGG_CALLER` dell'interno),
  `plan.outgoing` (context delle rotte dell'interno: `tenant-{slug}` o
  `tenant-{slug}-cos_{classe}`), `recording.occupant_steps` (registrazioni dell'interno quando
  la chiamata non parte dal suo endpoint), `mob_{n}` e `as_{n}` come precedenti di «la chiamata
  esce come l'interno». Marcatori `UserEvent(YggStep,kind: …)` letti dal collettore.
- **Eventi** (pezzo 3): `CallTracker` con un `Collector` suo; `call.held`/`call.resumed` dai
  `ChannelHold`/`ChannelUnhold` dei telefoni con `party`; `call.transferred` dai passi
  `transfer` del collettore; l'app degli eventi è `ARI_APP` (`run_events` con `subscribeAll`).
- **RBAC**: 20 moduli (`Module::ALL`), ultimo `Applications`; seed delle ACL alla 10; i moduli
  si serializzano col nome della variante; etichette e descrizioni italiane in
  `Module::label_it`/`description_it`.
- **v1**: `V1_ROUTES` in `api_v1/mod.rs`, `v1_permission`, `V1Caller` (`Session` o
  `Application`), `V1Tenant`; `GET /api/v1/calls/active` (`ActiveCalls: Elenco`); errore
  unico; `ServiceError::Unavailable` per un servizio non collegato (come `conference_control`).
- **Legame utente-interno**: il documento dell'interno ha `user_id` (un utente, un interno).
- **16l caso 11** (spec del pezzo 4 §9, ADR-0005): il tratto a richiesta resta aperto dopo il
  trasferimento cieco di chi chiama verso una destinazione che registra; da riprendere qui «se i
  trasferimenti passano dal server».

## 6. Il modello: due lati nel bridge del server

Ogni chiamata controllabile ha un bridge `mixing` del server con **due lati**. Un lato è un
canale del server nel bridge:
- il canale vero di chi chiama (`PJSIP/…`, fermo in `sys_dial`), come nel pezzo 4;
- il `;1` di una gamba `Local` del server: la gamba del pezzo 4 (`ygg-leg-…`), la gamba
  d'anello del click-to-call (`ygg-c2c-…`) o una gamba di consultazione (`ygg-cns-…`).

Dietro il `;1` c'è il `;2`, che esegue un `Dial()` nel dialplan; chi risponde a quel `Dial` è la
**parte** di quel lato. I comandi non toccano mai i canali dei telefoni dietro un `;2`: spostano,
chiudono o aggiungono canali **del bridge del server**. Così il controllo è lo stesso per una
chiamata fatta dal telefono, per una che arriva dal provider e per un click-to-call.

Oltre ai due lati, una sessione può avere:
- un **bridge d'attesa** `holding` (`ygg-hold-{uniqueid}`) con il lato in attesa e la musica;
- una **consultazione**: una gamba `ygg-cns-…` nel bridge principale accanto al lato di chi
  trasferisce, mentre l'altro lato è nel bridge d'attesa.

### 6.1 Chi è una parte (risoluzione degli interni)

Un comando arriva **per conto di un interno** (§9.3). Il server trova il lato di quell'interno al
momento del comando, sempre da capo, perché un trasferimento fatto dal telefono può aver
cambiato le parti **[scelta mia]**. Regole, in ordine, sul canale `c` di un lato:

1. `PJSIP/{slug}-{n}-…` di un interno del tenant (`tenant_of`): la parte è `n`; se `n` è una
   postazione, la parte è l'occupante letto da AstDB (`ygg/{slug}/hotdesk/{n}`, confermato da
   `ygg/{slug}/at/{occupante}`), altrimenti nessun interno.
2. `PJSIP/…` di un trunk: parte esterna (nessun interno).
3. Gamba d'anello `ygg-c2c-…`: l'interno del click-to-call (scritto nella sessione).
4. `Local/…@tenant-{slug}-mob_{n}…`: l'interno `n` (il suo cellulare).
5. Ogni altro `Local/…;1` (gamba, consultazione, `Local` messo da Asterisk con un REFER, membro
   di ring group): si legge `BRIDGEPEER` dal `;2` gemello (stesso nome con `;2`, cercato in
   `GET /channels`) e si applicano queste regole al canale trovato, al più 4 passi. `BRIDGEPEER`
   vuoto: il lato squilla ancora, nessun interno.
   Nota del 2026-12-10 (Task 1, V5): mentre la gamba squilla il `;2` **non** ha `BRIDGEPEER`
   vuoto: il `Local` copia al `;2`, alla chiamata, le variabili del `;1`, e il `;1` è già nel
   bridge del server, quindi il `;2` riporta il canale del lato opposto (per esempio
   `PJSIP/acme-100-…`, chi chiama). Regola in più: un `BRIDGEPEER` che nomina un canale del
   server della stessa sessione (lato, consultazione, lato in attesa) o un canale che non esiste
   più vale come vuoto. Una variabile mai scritta dà **404** a `GET …/variable` (dopo un REFER,
   mentre il `;2` richiama, `BRIDGEPEER` non c'è): anche il 404 vale come vuoto.

Il risultato serve solo a scegliere il lato su cui agisce un interno e a dire chi ha messo in
attesa; non entra nello storico. Prova: V5 del §17.

### 6.2 Contesti nuovi del dialplan

Per ogni interno con un numero che è un identificatore, che non è una postazione e il cui
endpoint non è chiuso (`EndpointSecurity::Closed`):

```
[tenant-{slug}-sys_cmd_{n}]          ; instradamento come l'interno n
include => {plan.outgoing}

[tenant-{slug}-sys_cmdtr_{n}]        ; trasferimento cieco per conto dell'interno n
exten => _[*#+0-9]!,1,Set(YGG_CALLER={n})
 same => n,Set(YGG_OUT_CID=<CallerID in uscita di n, o vuoto>)
 same => n,Goto(tenant-{slug}-sys_cmd_{n},${EXTEN},1)

[tenant-{slug}-sys_cmdas_{n}]        ; chiamata come l'interno n
exten => _[*#+0-9]!,1,<caller_profile(n)>
 same => n,<recording.occupant_steps(n)>
 same => n,Goto(tenant-{slug}-sys_cmd_{n},${EXTEN},1)
```

e un context per il tenant (sempre presente, anche senza interni):

```
[tenant-{slug}-sys_c2cring]
exten => {n},1,Set(YGG_C2C_TO=${FILTER(0-9*#+,${YGG_C2C_TO})})
 same => n,GotoIf($[${LEN(${YGG_C2C_TO})} = 0]?refuse)
 same => n,GotoIf($[! ${DIALPLAN_EXISTS(tenant-{slug}-sys_cmd_{n},${YGG_C2C_TO},1)}]?refuse)
 same => n,<phone_steps(n) senza opzioni di registrazione, senza timeout>
 same => n,Hangup(${YGG_DIALCAUSE})
 same => n(refuse),Hangup(1)
```

- `sys_cmd_{n}` dà **l'instradamento** dell'interno (classe, rotte in uscita, interni,
  servizi) e nient'altro: è la destinazione dei `Goto` degli altri due context e il context del
  controllo `DIALPLAN_EXISTS`.
- `sys_cmdtr_{n}` serve al **trasferimento cieco** (nota del 2026-12-10, builder check): tiene
  il CallerID del trasferito (un interno chiamato vede chi è stato trasferito, come con un
  REFER), ma scrive `YGG_CALLER` e `YGG_OUT_CID` dell'interno che trasferisce. Così le regole
  delle rotte che guardano chi chiama vedono l'interno (sul `;2` di un `Local` non c'è un
  endpoint: `CHANNEL(endpoint)` darebbe un errore nel log) e un numero esterno vede il CallerID
  in uscita dell'interno, non quello di ripiego del trunk né un CallerID estraneo, che il
  provider potrebbe rifiutare **[scelta mia]**.
- `sys_cmdas_{n}` dà anche **l'identità** dell'interno (`caller_profile`: CallerID,
  `YGG_OUT_CID`, `YGG_CALLER`) e le sue registrazioni in uscita (`occupant_steps`, come per
  l'occupante di una postazione): serve al click-to-call e alla consultazione del trasferimento
  assistito, dove la destinazione vede chi trasferisce. Le registrazioni partono sul `;2` della
  gamba e la seguono: dopo un trasferimento continuano anche senza l'interno che le ha avviate
  (§11.4).
- `sys_c2cring` fa squillare i telefoni dell'interno e la postazione che occupa (mai follow-me,
  cellulare, voicemail, filtro), **dopo** aver controllato che il numero richiesto abbia una
  strada nella classe dell'interno: un numero senza rotta chiude con la causa 1 e l'interno non
  squilla. Il `Dial` passa da `dial_step` (subroutine del pezzo 4): il `;2` è un `Local` e fa il
  `Dial()` classico.
- Prefisso `sys_`: nessun context generato da nomi scelti dall'utente comincia con `sys_`
  (verifica nel Task 1).
- Nessun `UserEvent` in questi context: i marcatori li scrive il server (§10.1).
- Le regole del pezzo 4 restano: nessun `Dial(` fuori da `sys_dial` e `sys_dleg` (i passi
  usano `dial_step`); nessun `Hangup()` senza argomento; nessun `Set(__X=` nuovo.
- Testo esatto lasciato a chi costruisce, purché nomi, passi e ordine restino.
- Nota del 2026-12-10 (Task 2, revisione): in Asterisk `!` vale «zero o più caratteri
  qualsiasi», quindi `_[*#+0-9]!` vincola solo il primo carattere e `${EXTEN}` può contenere
  `,` o lettere. Il `Goto` di `sys_cmdtr_{n}` e `sys_cmdas_{n}` è quindi
  `Goto(tenant-{slug}-sys_cmd_{n},${FILTER(0-9*#+,${EXTEN})},1)`: la difesa non dipende solo
  dalla validazione di `to` nel server.

## 7. Click-to-call

### 7.1 Flusso

1. La v1 (§9) valida la richiesta e chiede al servizio `call_control` di avviare la chiamata
   dell'interno `A` verso `D`.
2. Il dispatcher apre una sessione nuova, la lega all'id `ygg-c2c-{k}` **prima** di creare il
   canale (come la gamba del pezzo 4), e la sessione chiede `originate_to_app`:
   `endpoint=Local/{A}@tenant-{slug}-sys_c2cring/n`, `app=yggdrasil-calls`,
   `appArgs=c2c,{slug}`, `channelId=ygg-c2c-{k}`, `otherChannelId=ygg-c2c-{k}-2`,
   `callerId=D` (il telefono di `A` vede il numero che sta per chiamare), `timeout=30`,
   variabile `_YGG_C2C_TO=D` (ereditata dal solo `;2`). `{k}`: 16 cifre esadecimali casuali.
   Il `linkedid` della chiamata è `ygg-c2c-{k}`: è l'`id` della chiamata nella v1, negli
   eventi e nello storico.
   Nota del 2026-12-10 (Task 1, V1): l'originate porta anche `formats=alaw,ulaw` (i codec degli
   endpoint generati). Senza `formats` e senza `originator` Asterisk crea il `Local` in
   `slin192`: la voce passa ricampionata e attenuata di 6 dB nei due sensi per tutta la
   chiamata; con `formats=alaw,ulaw` passa intatta. La gamba verso `D` eredita il formato con
   `originator`.
   Nota del 2026-12-10 (prova dal vivo): `formats` va solo sull'originate d'anello. Le gambe e le
   consultazioni (`POST /channels/create`) portano solo `originator`: Asterisk 22 rifiuta
   entrambi insieme con 400 «Originator and formats can't both be specified».
3. Il server scrive il marcatore `click_to_call` (§10.1) e registra la chiamata nel
   `CallRegistry` (`origin: click_to_call`, `answered: false`). La v1 risponde **202** con la
   chiamata (§9.4).
   Nota del 2026-12-10 (Task 1, V4 e V8): se il numero non ha strada il `;2` chiude in pochi
   millisecondi e il marcatore trova il `;1` già sparito: `POST /events/user` risponde **422**
   («Event source was not found»). Non è un errore del comando: la chiamata resta avviata
   (202), finisce con `failed` e lo storico la riconosce dalla gamba d'anello senza marcatore
   (§10.3).
4. Il `;2` esegue `sys_c2cring`: controlla la strada di `D`, poi fa squillare i telefoni di `A`.
   Con il numero senza strada chiude con la causa 1 e la chiamata finisce senza squilli.
5. `A` risponde: il `;1` entra in Stasis (`StasisStart` con `c2c,{slug}`, legato alla sessione).
   La sessione crea il bridge `ygg-call-ygg-c2c-{k}`, vi aggiunge il `;1`, crea la gamba verso
   `D` (`create_channel`: `endpoint=Local/{D}@tenant-{slug}-sys_cmdas_{A}/n`,
   `appArgs=leg,{slug}`, `channelId=ygg-leg-ygg-c2c-{k}`,
   `otherChannelId=ygg-leg-ygg-c2c-{k}-2`, `originator=ygg-c2c-{k}`), la aggiunge e la chiama
   (`dial` con `caller=ygg-c2c-{k}`). `A` sente il tono di chiamata (V2).
   Nota del 2026-12-10 (Task 1, V2, ripiego): Asterisk non manda alcun tono a un canale già
   risposto (il prodotto non ha `indications.conf`, e `tone:ring` senza zona non suona). Il
   server suona sul `;1` d'anello `tone:425/1000,0/4000` (lo squillo italiano scritto per
   esteso, che non dipende da `indications.conf`) con `play` e un id di playback suo,
   **prima del `dial`** della gamba, e lo ferma (`stop_playback`) al primo `PROGRESS`/`ANSWER`
   della gamba (evento `Dial` con quel `dialstatus`, `LegProgress`) o alla sua fine. Il tono
   avviato dopo il `dial` non va: con un 183 immediato il `PROGRESS` arriva prima che il tono
   esista, il tono non si ferma più e copre l'audio del provider (provato nel Task 1).
   Così l'audio di un 183 del provider arriva ad `A` dopo il tono: il limite del ripiego
   («l'audio prima della risposta si perde») non c'è.
6. Risposta di `D`: `Talking`, registro aggiornato (`answered: true`). Da qui la chiamata è come
   ogni altra (§8).
7. Nessuna risposta di `A` entro 30 s, `A` occupato o non registrato: l'originate fallisce, il
   `;1` sparisce senza entrare in Stasis (V1); la sessione si chiude e toglie la chiamata dal
   registro.
8. Nessuna risposta di `D` (occupato, irraggiungibile, rifiutato dalla rotta): la gamba esce; la
   sessione chiude il `;1` (cioè `A`) e il bridge. Nessun `continue`: il `;1` non ha un dialplan
   da riprendere **[scelta mia]**.

### 7.2 Regole

- `A`: interno del tenant con i context del §6.2 (non postazione, non chiuso); altrimenti 422
  `validation` su `extension`.
  Nota del 2026-12-10 (revisione finale): anche un interno con un numero non di sole cifre
  (per esempio `mario`) dà 422 su `extension`, con lo stesso messaggio («L'interno non esiste
  o non può avviare un click-to-call.»). La regola delle sole cifre per le parti (§6.1) è
  voluta: un interno così non sarebbe mai una parte della chiamata.
- `D`: `^\+?[0-9*#]{1,32}$` **[scelta mia]** (quello che un telefono compone); altrimenti 422
  `validation` su `to`. Se la classe di `A` non ha una strada, lo dice il dialplan (passo 4): la
  v1 risponde comunque 202 e la chiamata finisce con l'esito `failed` negli eventi e nello
  storico **[scelta mia]** (ARI non valuta `DIALPLAN_EXISTS` senza un canale).
- Al più **un** click-to-call in corso di avvio per interno (409 `click_to_call_pending`) e al
  più **10** per tenant (409 `too_many_pending`) **[scelta mia]**; «in corso di avvio» vuol dire
  finché `D` non risponde o la chiamata non finisce: un'applicazione sbagliata non fa
  squillare tutti i telefoni né parte verso numeri a pagamento in raffica.
- Il tasto `*1` di `A` non c'è nel click-to-call (il `Dial` d'anello non ha opzioni): limite
  scritto. Le regole di registrazione in uscita di `A` valgono (`occupant_steps`).

## 8. Comandi su una chiamata

Valgono per ogni sessione registrata. Nota del 2026-12-10 (builder check): una chiamata del
pezzo 4 si registra già quando la gamba squilla (`Ringing`, `answered: false`), non più alla
risposta, così si può riagganciare anche mentre squilla; un click-to-call si registra
all'originate. Lo stato della sessione per i comandi (`CallRegistry.state`, §9.4): `ringing`,
`talking`, `consulting`, `transferring`.
Nota del 2026-12-10 (Task 7): la riconciliazione registra anche le chiamate ricostruite mentre
la gamba squilla (`answered: false`). Fa eccezione un click-to-call ricostruito mentre la
destinazione squilla ancora: `;1` d'anello, gamba e bridge si chiudono, perché il `;1` d'anello
non ha un esito da ricevere né un dialplan da riprendere.

### 8.1 Riaggancio

Chiude ogni canale del server della sessione (lati, consultazione, lato in attesa) e i suoi
bridge; vale anche mentre squilla (per un click-to-call in squillo chiude il `;1` d'anello).
Chi chiama nel pezzo 4 si chiude, mai `continue`, anche mentre la gamba squilla: il riaggancio
chiude la chiamata intera, quindi interrompe anche un ring group in ordine o un trunk di
riserva che il dialplan avrebbe provato dopo **[scelta mia]** (è quello che chiede chi
riaggancia). Risposta 204.

### 8.2 Attesa e ripresa

- `hold` per conto di `A`: il lato **opposto** ad `A` (`T`) esce dal bridge principale
  (`remove_from_bridge`) ed entra nel bridge `holding` `ygg-hold-{uniqueid}` (creato alla prima
  attesa e tenuto fino alla fine), con la musica d'attesa sul bridge (`start_bridge_moh`, classe
  del tenant se esiste, altrimenti quella predefinita di Asterisk come oggi per il telefono).
  `A` resta solo nel bridge principale e non sente nulla; `T` sente la musica. Se `T` è un `;1`,
  la musica passa dal `;2` al telefono o al trunk.
- `resume`: `T` torna nel bridge principale; la musica si ferma.
  Nota del 2026-12-10 (Task 1, V3): `stop_bridge_moh` va **prima** di togliere `T` dal bridge
  d'attesa: con il bridge vuoto Asterisk ha già fermato la musica e `DELETE /bridges/{id}/moh`
  risponde 409 («Bridge isn't playing music»), che il runner tratta comunque come riuscito.
- Una sola attesa per chiamata: attesa già fatta dallo stesso interno → 200 senza cambiamenti;
  dall'altro lato → 409 `already_held`; `resume` senza attesa → 409 `not_held`.
- L'attesa fatta dal telefono (re-INVITE) resta indipendente, come nel pezzo 4.
- Marcatori `api_hold`/`api_resume` con `party: A` (§10.1).

### 8.3 Trasferimento cieco

Per conto di `A`, verso `to` (stesso formato di `D`, §7.2):
1. la sessione segna il lato di `A` come «in uscita» e lo chiude (`hangup`; se è chi chiama del
   pezzo 4, si chiude il suo canale; se è un `;1`, il `Local` chiude il `;2` e il telefono di
   `A` riceve il BYE: V7);
2. crea una gamba di consultazione `ygg-cns-{uniqueid}-{k}` (`{k}` progressivo nella sessione;
   `otherChannelId` con `-2`) verso `Local/{to}@tenant-{slug}-sys_cmdtr_{A}/n`, `appArgs=leg,{slug}`,
   `originator` = il canale di `T`, la aggiunge al bridge e la chiama con `caller` = `T`;
3. se `T` era in attesa, torna nel bridge principale;
4. marcatore `api_transfer` (`mode: blind`); risposta **202**.

`T` sente il tono di chiamata (V2; nota del 2026-12-10, Task 1, ripiego: il tono lo suona il
server su `T` prima del `dial` della consultazione, fermato al primo `PROGRESS`/`ANSWER` della
gamba (`LegProgress`) o alla sua fine, come nel §7.1 passo 5; se `T` era in attesa, torna nel
bridge principale e il tono parte prima del `dial`). La gamba nuova diventa il lato di `T` opposto; se esce senza
risposta, la sessione chiude `T` (come un trasferimento cieco fallito dal telefono). Se `T`
riaggancia mentre squilla, la sessione chiude la gamba. Stato `transferring` fino alla risposta,
poi `talking`.

### 8.4 Trasferimento assistito

1. `transfer` con `mode: attended`, per conto di `A`, verso `to`: `T` va in attesa (§8.2, con il
   marcatore `api_hold`); la sessione crea la consultazione verso
   `Local/{to}@tenant-{slug}-sys_cmdas_{A}/n` (la destinazione vede `A`), la aggiunge al bridge
   principale accanto ad `A` e la chiama con `caller` = il canale di `A`. Risposta **202**, stato
   `consulting`.
2. `transfer/complete` (anche mentre la consultazione squilla): chiude il lato di `A`, riporta
   `T` nel bridge principale con la consultazione, ferma la musica. Marcatori `api_resume` e
   `api_transfer` (`mode: attended`). Stato `talking` (o `transferring` se la consultazione
   squilla ancora). Risposta 200.
3. `transfer/cancel`: chiude la consultazione e riporta `T`; marcatore `api_resume`. 200.
4. La consultazione esce da sola (occupato, nessuna risposta, riaggancio di chi risponde):
   annullamento automatico (punto 3).
5. `A` riaggancia durante la consultazione: completamento automatico (punto 2), come il
   trasferimento assistito di Asterisk con `atxferdropcall=no` **[scelta mia]**.
6. `T` riaggancia durante la consultazione: `A` e la consultazione restano nel bridge e la
   chiamata continua fra loro (`talking`, nessun lato in attesa).
7. Un secondo `transfer` durante una consultazione: 409 `transfer_in_progress`;
   `complete`/`cancel` senza consultazione: 409 `no_transfer`.

Nota del 2026-12-10 (Task 1, V2, ripiego): mentre la consultazione squilla, il tono lo suona il
server sul canale del lato di `A` (punto 1), avviato prima del `dial` della consultazione,
fermato al primo `PROGRESS`/`ANSWER` della gamba (`LegProgress`) o alla sua fine; con `transfer/complete` mentre la consultazione squilla ancora
il tono passa a `T`, che rientra nel bridge principale accanto a una gamba che squilla.

### 8.5 Regole comuni

- Un comando alla volta per sessione: la sessione li esegue in ordine.
- `hold`, `resume`, `transfer` su una chiamata che squilla (nessuna risposta): 409
  `call_not_answered`.
- Un comando per conto di un interno che non è una parte della chiamata: 409 `not_a_party`.
  Se l'interno è su entrambi i lati, vale il lato di chi chiama **[scelta mia]**.
  Nota del 2026-12-10 (revisione finale): un trasferimento (cieco o assistito) apre una
  consultazione nei context `sys_cmdtr_{A}`/`sys_cmdas_{A}`, che esistono solo per gli
  interni con i context del §6.2. L'interno per conto di cui si trasferisce segue quindi le
  regole di `A` del §7.2 (sole cifre, non postazione, non chiuso): altrimenti 422
  `validation` su `extension` («L'interno non esiste o non può trasferire una chiamata.»),
  prima di ogni invio alla sessione. Gli altri comandi chiedono solo un interno esistente.
- Nota del 2026-12-10 (revisione finale): se un passo di un comando fallisce dopo che
  l'`api_hold` è partito (assistito che non riesce a creare o chiamare la consultazione,
  ripresa o annullamento che non riescono a riportare il lato in attesa), il ritorno del lato
  in attesa manda anche `api_resume`, in un lotto: eventi e storico non restano con
  un'attesa aperta. Se il passo fallito precede l'`api_hold` (attesa che non sposta il lato),
  nessun marcatore.
- Il lato in attesa, la consultazione e il lato di `A` in uscita sono canali che la sessione
  aspetta di veder sparire o spostarsi: la loro fine non chiude l'altra parte (diversamente da
  `Talking` del pezzo 4).
- Gli id dei canali e dei bridge nuovi seguono i Valori (§15); `ygg-cns-*` si tratta come
  `ygg-leg-*` nella riconciliazione (§11.3).
- Un trasferimento fatto dal telefono (REFER, `Transfer { channel, replaced }` del pezzo 4)
  durante un'attesa, una consultazione o un cieco in squillo non interrompe il comando: il
  canale nuovo prende il posto di quello sostituito, nel ruolo che aveva (lato, lato in attesa,
  consultazione), e Asterisk lo mette nel bridge dove stava quello sostituito **[scelta mia]**
  (nota del 2026-12-10, builder check). Un canale sostituito che resta in Stasis si chiude come
  nel pezzo 4.

## 9. API v1

### 9.1 Permesso

Modulo RBAC nuovo **`CallControl`** («Controllo delle chiamate», descrizione «Click-to-call,
riaggancio, attesa e trasferimento delle chiamate degli interni.»): `Elenco` vede l'elenco delle
chiamate controllabili, `Lettura` il dettaglio, `Scrittura` i comandi. Seed 11: `Scrittura` a
`tenant-admin`, `Nessuno` a `privacy-admin` **[scelta mia]** (come `Applications` nel seed 10).
`Module::ALL` passa a 21. Si concede alle applicazioni (non è fra `Users` e `Applications`).

### 9.2 Ambito (chi può agire su quale interno)

Nel servizio `services::call_control`, `CallScope`:
- `All`: un'applicazione con `CallControl: Scrittura`, o un utente con la sessione e
  `CallControl: Scrittura` (dai ruoli o dal breakglass);
- `Only(interno)`: per il pezzo 10 (token personale) e il pezzo 11 (Web CTI); qui solo nel
  servizio e nei suoi test. Con `Only`, `extension` è facoltativo e, se c'è, deve coincidere
  (403 `extension_not_allowed`); `DELETE` e `GET` vedono solo le chiamate di cui l'interno è
  parte.

Nota del 2026-12-10 (Task 8): come il servizio fissa l'interno per conto di cui si agisce
(`extension` della richiesta alla sessione):
- `All`: l'interno del corpo. È obbligatorio per click-to-call, `hold`, `resume` e `transfer`
  (422 `validation` su `extension` se manca); per un comando deve esistere nel tenant, per il
  click-to-call deve avere i context del §6.2. `DELETE`, `transfer/complete` e
  `transfer/cancel` non hanno corpo e passano `None`: il riaggancio passa sempre, completamento
  e annullamento agiscono per chi ha aperto la consultazione (`held_by`), che è anche l'interno
  scritto nell'audit.
- `Only(n)`: sempre `n`, su ogni rotta, anche `DELETE`, `complete` e `cancel`, così la sessione
  rifiuta con `not_a_party` se `n` non è una parte. Per `DELETE` il rifiuto diventa 404
  `not_found` (la chiamata non è fra quelle di `n`). `GET` ed elenco filtrano con l'istantanea
  degli eventi (chi chiama, chi è chiamato, chi ha risposto) e con `held_by`: con `Only` una
  chiamata che l'istantanea non conosce ancora non è visibile.
- La v1 usa sempre `All`: `Only` vive solo nel servizio e nei suoi test (pezzi 10 e 11).
- Ordine dei controlli di un comando: corpo e campi (422), coda dei comandi (503 senza
  Asterisk), registro (404 o 409 `call_not_controllable`), poi la sessione.
- I limiti del click-to-call li tiene il servizio: una voce prenotata prima dell'invio (due
  richieste insieme non passano entrambe), confermata con l'`id` e tolta quando la
  destinazione risponde (`answered`), quando la chiamata lascia il registro o subito se l'avvio
  fallisce.

### 9.3 Rotte

| Metodo e percorso | Permesso | Corpo | Risposta |
|---|---|---|---|
| `POST /api/v1/calls` | CallControl: Scrittura | `{"extension", "to"}` | 202 `ControlledCall`, `Location` |
| `GET /api/v1/calls` | CallControl: Elenco | cursore (`limit`, `cursor`) | 200 pagina di `ControlledCall` |
| `GET /api/v1/calls/{id}` | CallControl: Lettura | — | 200 `ControlledCall` |
| `DELETE /api/v1/calls/{id}` | CallControl: Scrittura | — | 204 |
| `POST /api/v1/calls/{id}/hold` | CallControl: Scrittura | `{"extension"}` | 200 `ControlledCall` |
| `POST /api/v1/calls/{id}/resume` | CallControl: Scrittura | `{"extension"}` | 200 `ControlledCall` |
| `POST /api/v1/calls/{id}/transfer` | CallControl: Scrittura | `{"extension", "to", "mode": "blind" \| "attended"}` | 202 `ControlledCall` |
| `POST /api/v1/calls/{id}/transfer/complete` | CallControl: Scrittura | — | 200 `ControlledCall` |
| `POST /api/v1/calls/{id}/transfer/cancel` | CallControl: Scrittura | — | 200 `ControlledCall` |

- `{id}` è il `linkedid` (l'`id` degli eventi e dello storico). `GET /api/v1/calls/active`
  resta com'è (rotta statica, vince sul parametro).
- `extension` obbligatorio con l'ambito `All` (chi agisce), corpo JSON con
  `deny_unknown_fields`.
- `complete` e `cancel` agiscono per conto di chi ha aperto la consultazione.
- Ogni rotta ha la sua `PermissionDeclaration`, il suo `#[utoipa::path]` e i test 200/401/403.

### 9.4 Risorsa `ControlledCall`

```json
{
  "id": "1795506737.1",
  "origin": "phone",
  "state": "consulting",
  "held_by": "158",
  "consultation": {"to": "156", "answered": false},
  "call": { …CallEventView del pezzo 3… }
}
```

- `origin`: `phone` (chiamata del pezzo 4) o `click_to_call`.
- `state`: `ringing`, `talking`, `consulting`, `transferring`.
  Nota del 2026-12-10 (Task 6, revisione): se il trasferito riaggancia durante una
  consultazione che squilla ancora (§8.4 punto 6), la chiamata passa a `transferring`. Chi
  trasferisce sente il tono e aspetta la risposta della consultazione, poi si va in `talking`.
  Se uno dei due esce prima, si chiude anche l'altro, come nel cieco.
- `held_by`: interno che ha messo in attesa, `null` senza attesa.
- `consultation`: solo in `consulting`; `to` con lo stesso mascheramento dei numeri dello
  storico: senza `PersonalData: Lettura` tutto ciò che non è un interno del tenant è
  mascherato.
  Nota del 2026-12-10 (revisione finale): la frase precedente diceva «numero esterno
  mascherato». Era imprecisa: anche un numero corto che non è un interno (per esempio `112`) è
  mascherato, come già diceva la nota del §9.5.
- `call`: la chiamata come la vede l'istantanea degli eventi del pezzo 3 (stessi campi e
  mascheramenti di `data.call`), `null` se l'istantanea non la conosce ancora.
- L'elenco è a cursore sull'`id`, solo chiamate del tenant presenti nel `CallRegistry`.

### 9.5 Errori

| Stato | `code` | Quando |
|---|---|---|
| 400 | `validation` | corpo non JSON |
| 422 | `validation` | campo sconosciuto, `mode` sconosciuto o valore del tipo sbagliato (`field` indica quale) |
| 401 | come la v1 | credenziale assente o non valida |
| 403 | `forbidden` | manca `CallControl` al livello della rotta |
| 403 | `extension_not_allowed` | ambito `Only` e interno diverso |
| 404 | `not_found` | `id` sconosciuto nel tenant (anche se esiste in un altro) |
| 409 | `call_not_controllable` | la chiamata esiste nell'istantanea degli eventi del tenant ma non nel `CallRegistry` (ripiego, coda, servizio) |
| 409 | `call_not_answered`, `not_a_party`, `already_held`, `not_held`, `transfer_in_progress`, `no_transfer`, `click_to_call_pending`, `too_many_pending` | §7.2, §8 |
| 422 | `validation` | `extension` o `to` non validi (`field` indica quale) |
| 429 | come la v1 | limite di frequenza |
| 503 | `call_control_unavailable` | `yggdrasil-calls` non connessa, o la sessione non risponde entro 5 s |

Nota del 2026-12-10 (Task 8, revisione): un campo sconosciuto (`deny_unknown_fields`) o un
`mode` sconosciuto danno **422** `validation`, non 400: è la regola dell'estrattore comune della
v1 (`V1Json`), uguale in tutte le rotte. Il 400 resta per il JSON rotto (sintassi). Con l'ambito
`Only(n)`, una chiamata dell'istantanea non registrata dà 409 `call_not_controllable` solo se `n`
ne è parte; altrimenti 404, perché la sua esistenza non trapeli. Il mascheramento di
`consultation.to` segue lo storico: in chiaro un interno del tenant, mascherato ogni altro
numero (anche corto, per esempio `112`) senza `PersonalData: Lettura`.

Nota del 2026-12-10 (builder check): ogni richiesta porta una **scadenza** (5 s dalla
ricezione). La sessione scarta un comando scaduto senza eseguirlo, così un 503 vuol dire
sempre «non fatto» e un client che riprova non trasferisce due volte né avvia due
click-to-call. Un comando iniziato prima della scadenza va fino in fondo: la sessione risponde
comunque e il servizio, se ha già risposto 503, scrive l'audit lo stesso (lo riceve dalla
sessione), così nessun comando eseguito manca dall'audit **[scelta mia]**.

### 9.6 Audit

Ogni comando riuscito scrive una voce: `calls.click_to_call`, `calls.hangup`, `calls.hold`,
`calls.resume`, `calls.transfer`, `calls.transfer_complete`, `calls.transfer_cancel`, con
l'attore (utente o `applicazione:<id>`), l'`id` della chiamata, l'interno che agisce e il modo
del trasferimento. **Nessun numero** di destinazione nei dettagli **[scelta mia]**: lo storico
lo tiene con i suoi mascheramenti e l'`id` lo collega.

## 10. Eventi e storico

### 10.1 Marcatori del server

Il server scrive i marcatori dei comandi con un evento utente di ARI:
`POST /ari/events/user/YggStep?application={ARI_APP}&source=channel:{id}` con le variabili nel
corpo. Asterisk lo consegna al WebSocket degli eventi (`subscribeAll`) come `ChannelUserevent`,
cioè come i marcatori `UserEvent(YggStep,…)` del dialplan, con l'istantanea del canale e il suo
`linkedid` (V4). `source`: un canale vivo della chiamata (il lato che resta).

| `kind` | Variabili | Quando |
|---|---|---|
| `click_to_call` | `extension: A` | dopo l'originate del §7.1 |
| `api_hold` | `party: A` | lato opposto in attesa |
| `api_resume` | `party: A` | lato opposto ripreso |
| `api_transfer` | `from: A`, `mode: blind\|attended` | §8.3 passo 4, §8.4 passo 2 |

Nessun numero nelle variabili: la destinazione la vede il collettore dal `Dial` della gamba.

### 10.2 Eventi del pezzo 3 (nessun tipo nuovo)

- `api_hold`/`api_resume` → `call.held`/`call.resumed` con `party` = l'interno `A` (chi mette in
  attesa, come per l'attesa dal telefono, f4d caso 6).
- `api_transfer` → `call.transferred` con `transfer` = `mode`, `step.from` = `A`, `step.subject`
  = la destinazione (dal passo `transfer` del collettore).
- Click-to-call: `call.started` una volta, con `caller` = `A`; `call.ringing` per lo squillo di
  `D` (non per quello di `A`, che si vede da `extension.state` di `A`) **[scelta mia]**;
  `call.answered` alla risposta di `D`; `call.ended`.
- Le gambe nuove (`sys_c2cring`, `sys_cmd_`, `sys_cmdtr_`, `sys_cmdas_`) non danno `call.started`.

Nota del 2026-12-10 (Task 5): `call.held` e `call.resumed` dal telefono e dall'API condividono
la stessa chiave dei cambi, cioè l'identificatore della parte: `101` per il canale
`PJSIP/acme-101-…` e per `party: 101`. Un'attesa dal telefono si può quindi riprendere
dall'API, e viceversa, senza `Held` doppi. Limite: una postazione occupata mette in attesa con
il numero della postazione, mentre l'API usa quello dell'occupante. Fra le due strade, per una
postazione, un `call.resumed` può mancare o un `call.held` può ripetersi.

### 10.3 Storico

Il collettore impara, in aggiunta:
1. `sys_c2cring`, `sys_cmd_`, `sys_cmdtr_` e `sys_cmdas_` sono gambe interne (`is_app_leg`), come `sys_dleg`;
2. un `Dial` il cui chiamante è il `;2` di una gamba in `sys_cmd_`, `sys_cmdtr_` o `sys_cmdas_` vale come un
   `Dial` della chiamata (passo `ring` sul destinatario), come il `;2` di `sys_dleg`;
3. il `Dial` del `;2` di `sys_c2cring` è lo squillo di `A`: passo **`click_to_call`** (subject
   `A`, esito `answered` alla risposta, altrimenti l'esito del `Dial`), mai `ring` né
   `answered_by`;
4. il marcatore `click_to_call` fissa `caller` = `A` e la direzione dal destinatario
   (`outbound` verso un trunk, `internal` verso un interno);
   nota del 2026-12-10 (Task 5): se `D` non ha mai squillato (`A` non risponde, numero senza
   strada), la rotta non è mai stata provata. La direzione viene allora da un'euristica:
   `outbound` se `D` non ha la forma di un interno, cioè non ha solo cifre quante quelle di
   `A`. Un numero esterno corto come un interno risulta `internal`; un interno con più cifre
   di `A` risulta `outbound`;
5. il marcatore `api_transfer` apre il passo `transfer` di oggi (`from` = `A`, `subject` = la
   destinazione della gamba di consultazione, `detail` = `blind` o `attended`);
   nota del 2026-12-10 (Task 5): il server scrive il marcatore dopo la creazione della
   consultazione e prima del suo `dial`. Così `transfer` precede lo squillo della
   destinazione, come dal telefono. Limite: un marcatore arrivato prima che la gamba di
   consultazione sia nella chiamata non ha destinazione e si ignora (solo un `debug!`), e il
   passo `transfer` manca;
6. `api_hold`/`api_resume` non aprono passi (come l'attesa dal telefono);
7. i bridge `ygg-hold-*` non sono un trasferimento né un parcheggio.

Record attesi (prova con le fixture del Task 1):

| Scena | `caller` | `callee` | `outcome` | passi principali |
|---|---|---|---|---|
| click-to-call verso esterno, risposta | A | D (mascherato senza `PersonalData`) | `answered` | `click_to_call` (A, answered), rotta e trunk come oggi, `ring` D, `hangup` |
| click-to-call verso interno, risposta | A | D | `answered` | `click_to_call`, `ring` D |
| click-to-call, `A` non risponde | A | D | `no_answer` | `click_to_call` (A, no_answer), `hangup` |
| click-to-call, numero senza strada | A | D | `failed` | `click_to_call` (A, failed) |
| click-to-call, `D` occupato | A | D | `busy` | `click_to_call`, `ring` D (busy) |
| attesa e ripresa dall'API | invariati | invariati | invariato | nessun passo nuovo |
| cieco dall'API (chi agisce è il chiamato) | come prima | come oggi dopo un trasferimento | `answered` | `transfer` (blind, da A) |
| cieco dall'API (chi agisce è chi chiama) | come prima | come oggi | `answered` | `transfer` (blind, da A) |
| assistito dall'API, completato | come prima | come oggi | `answered` | `ring` della consultazione, `transfer` (attended) |
| assistito dall'API, annullato | come prima | invariato | `answered` | `ring` della consultazione, nessun `transfer` |

Nota del 2026-12-10 (Task 1, V4 e V9): nella scena «numero senza strada» non c'è il marcatore
`click_to_call` (il `;1` sparisce prima che il server lo scriva) né un `Dial`: il collettore
riconosce il click-to-call dal `;2` in `sys_c2cring` (exten = `A`, `ChannelVarset` di
`YGG_C2C_TO` = `D`, fine con causa 1) e dà lo stesso record della tabella. Nelle fixture ci
sono anche i playback del tono del server (`PlaybackStarted`, `PlaybackContinuing`,
`PlaybackFinished`) e il bridge `holding` `ygg-hold-*`: nessun passo.

Il valore esatto di ogni campo lo fissa il Task 1 con le fixture reali e il test del collettore;
«come oggi» vuol dire lo stesso valore del trasferimento fatto dal telefono nella stessa scena.

## 11. Server

### 11.1 Moduli

- `calls/session.rs`: la macchina pura cresce con i lati, l'attesa, la consultazione e il
  click-to-call (§11.2). Nessun I/O, nessun orologio, come oggi.
- `calls/runner.rs`: esegue le azioni nuove, risolve le parti (§6.1) e risponde ai comandi.
- `calls/mod.rs`: il dispatcher riceve anche le richieste di comando (`ControlRequest`) da una
  coda nuova, apre le sessioni del click-to-call, inoltra i comandi alla sessione della
  chiamata (cercata nel registro per `linkedid` e tenant).
- `calls/reconcile.rs`: i casi nuovi del §11.3.
- `services/call_control.rs`: validazione, ambito, limiti, audit, attesa della risposta della
  sessione (5 s); usato dalla v1 e, nei pezzi 10 e 11, dalle altre superfici.
- `api_v1/calls.rs`: handler sottili.
- `ServicesShared::call_control()` → la coda dei comandi, collegata da `run_calls`;
  `ServiceError::Unavailable` se non c'è (come `conference_control`).

### 11.2 Macchina a stati (aggiunte)

Stati nuovi accanto a quelli del pezzo 4: `Originating` (click-to-call, squilla `A`),
`Consulting`, `Transferring`. `Talking` tiene i due lati, l'attesa facoltativa e i canali in
uscita. Ingressi nuovi: `Originate { slug, extension, to, id }`, `C2cAnswered` (`StasisStart`
del `;1` d'anello), `Command { command, side }` con il lato già risolto dal runner (la
risoluzione fa I/O), `PartyGone { channel }` (fine di un canale della sessione), `ConsultAnswered`.
Azioni nuove: `Originate(AppOriginate)`, `MoveToHold { channel }`, `MoveToMain { channel }`,
`StartHoldMusic`, `StopHoldMusic`, `Marker { kind, vars }`, `CreateConsult(AppCreate)`,
`DialConsult`, `Reply(Result<…, CommandError>)`, `UpdateRegistry`.

| Ingresso | Stato | Azioni |
|---|---|---|
| `Originate` | `Idle` | `Originate`, `Marker click_to_call`, `Register` (non risposta), `Reply(202)`; `Originating` |
| errore dell'originate | `Originating` | `Unregister`, `Reply(503)`; `Closed` |
| `PartyGone(;1 d'anello)` | `Originating` | `Unregister`; `Closed` |
| `TenantChecked { active: true }` | `Checking` | come il pezzo 4, più `Register` con `answered: false` dopo `DialLeg` (nota del 2026-12-10) |
| `C2cAnswered` | `Originating` | `CreateBridge`, `AddToBridge(;1)`, `CreateLeg(verso sys_cmdas_A)`, `AddToBridge(gamba)`, `DialLeg`; `Ringing` (variante click-to-call: nessun `ReadResult` né `Continue`) |
| `LegDestroyed` | `Ringing` click-to-call | lotto: `Hangup(;1)`, `DestroyBridge`, `Unregister`; `Closed` |
| `LegAnswered` | `Ringing` | come il pezzo 4, con `UpdateRegistry(answered)` al posto di `Register` |
| `LegDestroyed` o `CallerDestroyed` | `Ringing` del pezzo 4 | come il pezzo 4, più `Unregister` |
| `Command(Hold, lato di A)` | `Talking` | `MoveToHold(T)` (crea il bridge d'attesa la prima volta), `StartHoldMusic`, `Marker api_hold`, `UpdateRegistry`, `Reply` |
| `Command(Resume)` | `Talking` con attesa | `MoveToMain(T)`, `StopHoldMusic`, `Marker api_resume`, `UpdateRegistry`, `Reply` |
| `Command(Blind, to)` | `Talking` | `Hangup(lato A)` segnato in uscita, `CreateConsult(sys_cmd_A)`, `AddToBridge`, `DialConsult`, `MoveToMain(T)` se in attesa, `Marker api_transfer blind`, `Reply(202)`; `Transferring` |
| `Command(Attended, to)` | `Talking` | come `Hold`, poi `CreateConsult(sys_cmdas_A)`, `AddToBridge`, `DialConsult`, `Reply(202)`; `Consulting` |
| `Command(Complete)` o `PartyGone(lato A)` | `Consulting` | `Hangup(lato A)` segnato in uscita, `MoveToMain(T)`, `StopHoldMusic`, `Marker api_resume`, `Marker api_transfer attended`, `Reply`; `Talking` o `Transferring` |
| `Command(Cancel)` o `PartyGone(consultazione)` | `Consulting` | `Hangup(consultazione)`, `MoveToMain(T)`, `StopHoldMusic`, `Marker api_resume`, `Reply` se comando; `Talking` |
| `PartyGone(T)` | `Consulting` | `StopHoldMusic`; la consultazione diventa l'altro lato; `Talking` (o `Ringing`-consultazione se squilla) |
| `ConsultAnswered` | `Transferring` | `UpdateRegistry`; `Talking` |
| `PartyGone(consultazione)` | `Transferring` | lotto: `Hangup(T)`, `DestroyBridge`, `Unregister`; `Closed` |
| `PartyGone(T)` | `Transferring` | lotto: `Hangup(consultazione)`, `DestroyBridge`, `Unregister`; `Closed` |
| `PartyGone(canale in uscita)` | qualsiasi | nessuna (atteso) |
| `PartyGone(lato)` | `Talking` | come `LegDestroyed`/`CallerDestroyed` del pezzo 4, più la chiusura del bridge d'attesa |
| `Command(Hangup)` | qualsiasi dopo `Idle` | lotto: `Hangup` di ogni canale della sessione, `DestroyBridge` dei bridge, `Unregister`, `Reply(204)`; `Closed` |
| comando non valido nello stato | — | `Reply(409 …)` (§9.5), nessuna altra azione |

- Se un passo di un comando fallisce (errore ARI), la sessione prova a tornare allo stato di
  prima (per esempio `MoveToMain(T)` dopo un `MoveToHold` riuscito a metà) e risponde 503
  `call_control_unavailable`; se non ci riesce, chiude la chiamata con un lotto (meglio una
  chiamata chiusa che una parte isolata per sempre) **[scelta mia]**.
- Il lato di chi chiama del pezzo 4 resta speciale solo fino alla risposta (guardia, esito,
  `continue`); dopo la risposta i lati sono simmetrici e si chiudono sempre con `Hangup`.
- `Transfer { channel, replaced }` del pezzo 4 (REFER dal telefono) sostituisce il canale del
  lato giusto anche quando non è chi chiama.

### 11.3 Riconciliazione (aggiunte al §8.4 del pezzo 4)

- Bridge `ygg-hold-{u}` con un canale e bridge `ygg-call-{u}` vivo: il canale torna nel bridge
  principale (marcatore `api_resume` con `party` vuoto) **[scelta mia]**: dopo un riavvio
  nessuno ricorda chi aveva messo in attesa, e una parte non deve restare con la musica per
  sempre.
- Bridge `ygg-call-{u}` con tre canali (consultazione interrotta): si chiude la gamba di
  consultazione `ygg-cns-*` e `T` resta con `A` (annullamento) **[scelta mia]**.
- Bridge `ygg-hold-*` senza il suo bridge principale: se ne chiude il canale; vuoto, si
  distrugge.
- `;1` d'anello `ygg-c2c-*` in Stasis senza bridge e senza sessione (`A` ha risposto mentre il
  server era giù): si chiude (la chiamata verso `D` non è mai partita) **[scelta mia]**.
- `ygg-cns-*` si tratta come `ygg-leg-*` (il `;2`, `-2`, non si chiude mai).
  Nota del 2026-12-10 (revisione finale): una consultazione che fa da chi chiama (il
  trasferito è uscito) non è in un `Dial`: la ricostruzione non le scrive l'esito `ANSWER`.
- Nota del 2026-12-10 (revisione finale): un click-to-call rimasto nel suo bridge con il solo
  `;1` d'anello (`D` uscita mentre il server era giù) non aspetta esiti: il `;1` si chiude con
  il bridge, come ogni canale rimasto solo, senza esito né `continue`.
- Le sessioni ricostruite sono `Talking` senza attesa e senza consultazione; i comandi valgono
  da subito.
- Uno `StasisStart` `c2c,{slug}` senza sessione (risposta dopo un riavvio del server): il `;1`
  si chiude, come la gamba senza sessione del pezzo 4.

### 11.4 Registrazioni dopo un trasferimento (16l caso 11)

La nota del pezzo 4 chiedeva di riprendere la differenza «se i trasferimenti passano dal
server». Esito della verifica: **la differenza resta accettata** **[scelta mia]**.
- I trasferimenti fatti dal telefono (REFER) restano di Asterisk: il caso 11 della 16l non
  cambia.
- Anche un trasferimento cieco dall'API fatto da chi chiama lascia aperto il tratto a richiesta:
  `automixmon` lo ha avviato sul telefono del chiamato, che è dietro il `;2` della gamba, fuori
  dalla portata del server; ARI non ferma un `MixMonitor` e l'AMI è spento.
- Stessa natura (nota del 2026-12-10, builder check): le registrazioni in uscita dell'interno
  nel click-to-call e nella consultazione girano sul `;2` della gamba (`occupant_steps` in
  `sys_cmdas_`), e dopo un trasferimento continuano sulla conversazione fra il trasferito e la
  destinazione, senza l'interno che le ha avviate, come oggi fa la registrazione della rotta o
  del trunk dopo un trasferimento dal telefono. Differenza accettata **[scelta mia]**: la
  registrazione resta legata alla chiamata (stesso `linkedid`, visibile nello storico) e
  fermarla richiede un comando che ARI non ha. La consultazione e il click-to-call non si
  registrano «di meno» per evitarlo, perché una regola «registra tutte le uscite» deve valere
  anche per le chiamate nate dall'API.
- I limiti sono scritti nel README e in ADR-0006; nel backlog della Fase 11: fermare un
  `MixMonitor` da ARI quando Asterisk lo permetterà, o un `*1` mandato dal server alla gamba solo
  quando il server sa che il tratto è aperto.

## 12. Sicurezza e dati

- Tenant dalla credenziale (v1); il registro si consulta sempre con il tenant della credenziale;
  un `id` di un altro tenant dà 404 come uno inesistente.
- `to` validato con l'espressione del §7.2 e filtrato di nuovo dal dialplan (`FILTER` in
  `sys_c2cring`); il server non costruisce stringhe di `Dial()`: gli `endpoint` dei `Local`
  contengono solo `to` validato, il numero dell'interno (identificatore) e lo slug.
- La classe di servizio dell'interno decide le destinazioni raggiungibili (click-to-call e
  trasferimenti): l'API non dà più strade del telefono dell'interno.
- Limiti del click-to-call (§7.2) oltre al limite di frequenza per token.
- Log del modulo `calls` e del servizio: id di canali, `linkedid`, slug, interni, stati e
  codici; mai numeri esterni né CallerID. Audit senza numeri (§9.6).
- Controllo 13 di `check-security` (AMI spento) invariato; nessuna porta nuova.

## 13. Pannello e TUI

Solo il modulo nuovo, che compare da solo nelle schermate di ruoli e applicazioni (catalogo da
`Module::ALL`), con etichetta e descrizione italiane nel crate condiviso. Nessuna pagina nuova,
nessun componente fuori da rust-ui. I test che contano i moduli (20) passano a 21 di proposito.

## 14. Modello dati, migrazioni, backup

Seed delle ACL 11 (grant di `CallControl` ai ruoli built-in, idempotente, con la rimozione per il
ripristino come i seed precedenti). Nessuna collezione, nessuna migrazione degli utenti, catalogo
del backup invariato. Sessioni, registro e consultazioni in memoria.

## 15. Valori esatti

| Voce | Valore |
|---|---|
| modulo | `CallControl`, «Controllo delle chiamate»; seed 11: `tenant-admin` Scrittura, `privacy-admin` Nessuno; `Module::ALL` = 21 |
| context | `tenant-{slug}-sys_c2cring` (per tenant, exten = numero dell'interno); `tenant-{slug}-sys_cmd_{n}` (`include` di `plan.outgoing`); `tenant-{slug}-sys_cmdtr_{n}` e `tenant-{slug}-sys_cmdas_{n}` (exten `_[*#+0-9]!`) |
| variabile | `YGG_C2C_TO` (`C2C_TO_VAR`), scritta dal server come `_YGG_C2C_TO` |
| gamba d'anello | `Local/{A}@tenant-{slug}-sys_c2cring/n`; `channelId=ygg-c2c-{k}`, `otherChannelId=ygg-c2c-{k}-2`, `{k}` 16 cifre esadecimali; `appArgs=c2c,{slug}`; `callerId={D}`; `timeout=30` (`C2C_RING_TIMEOUT_S`) |
| gamba verso `D` | `Local/{D}@tenant-{slug}-sys_cmdas_{A}/n`; `ygg-leg-ygg-c2c-{k}` e `-2`; `appArgs=leg,{slug}` |
| consultazione | `ygg-cns-{uniqueid}-{j}` e `-2` (`j` da 1); cieco `Local/{to}@tenant-{slug}-sys_cmdtr_{A}/n`, assistito `Local/{to}@tenant-{slug}-sys_cmdas_{A}/n`; `appArgs=leg,{slug}` |
| bridge | principale `ygg-call-{uniqueid}` (`mixing`); attesa `ygg-hold-{uniqueid}` (`holding`); per il click-to-call `{uniqueid}` = `ygg-c2c-{k}` |
| marcatori | evento utente ARI `YggStep`, `application=ARI_APP`, `source=channel:{id}`; `kind` = `click_to_call`, `api_hold`, `api_resume`, `api_transfer` (§10.1) |
| `to` e `D` | `^\+?[0-9*#]{1,32}$` |
| limiti click-to-call | 1 in squillo per interno, 10 per tenant |
| attesa della risposta di una sessione | 5 s, poi 503 `call_control_unavailable`; scadenza della richiesta 5 s, comando scaduto scartato |
| risoluzione delle parti | `BRIDGEPEER` del `;2` gemello, al più 4 passi (§6.1) |
| storico | passo `click_to_call` (subject `A`): esito del `Dial` dello squillo di `A`, `non riuscito` se `A` non ha mai squillato (numero senza strada); passo `transfer` dall'API: `detail` = `cieco` o `con consultazione`, esito `Success`; nel registro chiamate (web e TUI) «Click-to-call dall'interno {A}» e, nella tabella, `Click-to-call` / `interno {A}` / esito |
| e2e | sezione `f4e`, `[f4e]=16c` in `e2e_select`, dopo la `f4d` e prima della 17; interni 156, 157 e 158 (porte 5115, 5116 e 5117), numero esterno `0699887756` risposto dal provider, applicazioni `f4e-crm` e `f4e-lettore`, variabili e file con il prefisso `f4e_`; tutti da verificare liberi nell'intero script (il Task 9 li cambia se non lo sono) |

Nota del 2026-12-10 (revisione finale): la riga «storico» riporta le etichette reali del
collettore (`cdr/collector.rs`). Il §10.3 parla di `detail` = `blind` o `attended`, ma lo
storico scrive `cieco` e `con consultazione`, come per i trasferimenti dal telefono. Il passo
`click_to_call` senza squillo ha esito `non riuscito`. Il registro chiamate aveva un ramo
generico per il passo (`click_to_call: 156`): ora ha frase, colonne e icona dello squillo.

## 16. Test (Rust)

- **Generatore**: `c2c_ring_text` (passi e ordine del §6.2, `FILTER`, `DIALPLAN_EXISTS` prima
  del `Dial`, nessuna opzione di registrazione); `cmd_context_includes_outgoing` (classe,
  senza classe, classe sparita); `cmdtr_sets_caller_and_out_cid_only`; `cmdas_sets_profile_then_goto`; `no_cmd_for_desks_or_closed`;
  `tenant_without_extensions_has_c2cring`; i test del pezzo 4 (`no_bare_dial`,
  `hangup_keeps_dial_cause`, `inherited_vars_complete`) verdi con i context nuovi; snapshot
  riaccettati con la sola aggiunta dei context.
- **ARI**: `user_event_request` (percorso, `application`, `source`, corpo `variables`);
  `originate_other_channel_id`.
- **RBAC**: `call_control_module` (etichetta, descrizione, posizione in `ALL`); seed 11
  idempotente e reversibile; i conteggi dei moduli a 21.
- **Sessione** (pura): una prova per riga del §11.2, più `click_to_call_flow`,
  `c2c_extension_no_answer`, `c2c_destination_busy_closes_extension`,
  `hold_moves_other_side`, `hold_twice_same_side_is_noop`, `hold_other_side_conflict`,
  `resume_without_hold_conflict`, `blind_hangs_up_actor_and_dials`,
  `blind_failed_closes_transferee`, `attended_complete`, `attended_cancel`,
  `consult_gone_cancels`, `actor_gone_completes`, `transferee_gone_keeps_consult`,
  `leaving_channel_does_not_close_call`, `hangup_closes_everything`,
  `command_while_ringing_conflict`, `failed_move_rolls_back`,
  `phone_call_registered_while_ringing`, `hangup_while_ringing_closes_caller_without_continue`,
  `refer_during_hold_swaps_in_place`, `expired_command_skipped`.
- **Runner e dispatcher** (finto `ServicesAri`): `party_resolution` (PJSIP, postazione con
  occupante, trunk, `ygg-c2c`, `mob_`, catena di `Local` con `BRIDGEPEER`, limite di 4 passi);
  `command_routed_by_linkedid_and_tenant`; `other_tenant_not_found`; `session_reply_timeout`;
  `c2c_start_without_session_hung_up`; `markers_sent_with_events_app`; `logs_have_no_numbers`.
- **Riconciliazione**: i casi del §11.3.
- **Servizio** (`services::call_control`): `audit_after_late_reply`, `scope_all_and_only`, `to_validation`,
  `extension_validation`, `pending_limits`, `not_controllable_vs_not_found`, `audit_without_numbers`.
- **v1**: 200/202/204/401/403 per rotta, 404 di un altro tenant, 409 e 422 del §9.5, 503 senza
  `yggdrasil-calls`; inventario OpenAPI; `GET /api/v1/calls/active` invariato.
- **Storico ed eventi**: `cdr_commands::*` su ogni fixture del Task 1 con i record del §10.3;
  `events_calls::api_markers` (`call.held`, `call.resumed`, `call.transferred` con `party` e
  `step` giusti; nessun `call.started` per le gambe nuove); i test esistenti invariati.

## 17. Comportamenti di Asterisk 22.11 da provare (Task 1)

Prova su Asterisk reale come quelle del pezzo 4, con lo script in
`packaging/test/sipp/spike-call-commands/` e il resoconto in
`docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`. Ogni voce ha un ripiego deciso ora;
un esito senza ripiego ferma l'esecutore, che chiede al coordinatore.

| | Cosa | Atteso | Ripiego se fallisce |
|---|---|---|---|
| V1 | `POST /channels` (originate) di `Local/{A}@sys_c2cring/n` verso l'app con `channelId`, `otherChannelId`, `callerId`, `timeout=30`, variabile `_YGG_C2C_TO` | il telefono vede `callerId`; `StasisStart` del `;1` solo alla risposta; senza risposta il `;1` sparisce con `ChannelDestroyed` consegnato all'app; `linkedid` = `channelId`; il `;2` legge `YGG_C2C_TO` | `StasisStart` prima della risposta: la sessione aspetta `ChannelStateChange` a `Up`; `callerId` non visto: `Set(CALLERID(num)=${YGG_C2C_TO})` nel context d'anello; `ChannelDestroyed` non consegnato: la sessione chiude dopo `timeout` + 5 s se il canale non esiste più (`GET /channels`) |
| V2 | tono di chiamata verso un canale già risposto (`A` nel click-to-call, `T` nel cieco) mentre la gamba squilla; 183 con audio da un trunk | `A` e `T` sentono il tono (RTP verso il telefono); l'audio del 183 passa | il server riproduce `tone:ring` sul canale del lato risposto fino alla risposta della gamba; l'audio prima della risposta si perde (limite scritto) |
| V3 | spostamento fra il bridge `mixing` e un `holding` (`removeChannel` poi `addChannel`), musica sul bridge d'attesa, con `T` = chi chiama (`PJSIP`) e `T` = `;1` di una gamba | `T` sente la musica (anche attraverso `;1`/`;2`); `A` non sente `T` e `T` non sente `A`; il ritorno ripristina l'audio nei due sensi | musica sul canale (`POST /channels/{T}/moh`) e `mute` nei due sensi dei due lati nel bridge principale |
| V4 | `POST /events/user/YggStep?application={ARI_APP}&source=channel:{id}` con `variables` | `ChannelUserevent` sul WebSocket `subscribeAll` di `ARI_APP` con `eventname` `YggStep`, le variabili in `userevent` e il `linkedid` del canale | il server inietta un `ChannelUserevent` equivalente nel flusso degli eventi ARI che alimenta registro ed eventi (stessa forma), con un test che ne confronta la forma con quella del dialplan |
| V5 | `GET /channels/{;2}/variable?variable=BRIDGEPEER` per la gamba del pezzo 4 (chiamata a un interno, a un ring group, al cellulare) | il nome del canale con cui il `;2` è collegato; vuoto mentre squilla | la parte del lato della gamba viene da `answered_by` dell'istantanea degli eventi (`Collector::peek`); dopo un REFER del telefono quel lato è senza interno fino alla fine (limite scritto) |
| V6 | consultazione nel bridge principale accanto ad `A` mentre `T` è nel bridge d'attesa; completamento (chiusura di `A` e ritorno di `T`); annullamento | `A` parla con la consultazione; dopo il completamento `T` parla con la destinazione nei due sensi | nessuno: ci si ferma e si chiede |
| V7 | `DELETE /channels/{;1}` della gamba del pezzo 4 con il chiamato in conversazione | il `;2` e il telefono del chiamato si chiudono (BYE) e chi chiama resta nel bridge, ancora in Stasis | nessuno: ci si ferma e si chiede |
| V8 | `DIALPLAN_EXISTS(tenant-…-sys_cmd_{n},{D},1)` con `include` e pattern; `Hangup(1)` del `;2` d'anello | vero per un numero con rotta nella classe, falso senza; con falso l'originate fallisce senza squillare il telefono | il controllo si toglie dal context d'anello: un numero senza strada fa squillare `A` e la chiamata finisce dopo la risposta (limite scritto) |
| V9 | sequenze ARI (`subscribeAll`) delle scene del §10.3 | registrate come fixture | nessuno (servono al Task 5) |

Fixture in `crates/yggdrasil-server/tests/fixtures/cdr/commands/<scena>.jsonl`: `c2c_external_answered`,
`c2c_internal_answered`, `c2c_extension_no_answer`, `c2c_no_route`, `c2c_destination_busy`,
`api_hold_resume`, `api_blind_by_callee`, `api_blind_by_caller`, `api_attended_complete`,
`api_attended_cancel`. Le fixture si registrano con lo script della prova, che fa da server
(come lo spike del pezzo 4), con i context del §6.2 scritti a mano.

Nota del 2026-12-10 (Task 1, esiti; resoconto
`docs/progress/tasks/2026-12-10-prova-comandi-chiamate.md`):

| | Verdetto | Conseguenza |
|---|---|---|
| V1 | REALIZZABILE CON AVVERTENZA | tutto come atteso (`callerId` visto, `StasisStart` solo alla risposta, `ChannelDestroyed` con causa 19 dopo 30 s consegnato all'app, `linkedid` = `channelId`, il `;2` legge `YGG_C2C_TO`); in più `formats=alaw,ulaw` nell'originate (§7.1 passo 2) |
| V2 | IRREALIZZABILE | ripiego: tono suonato dal server, con `tone:425/1000,0/4000` (non `tone:ring`) e fermato al `PROGRESS` o all'`ANSWER` della gamba, quindi l'audio del 183 passa (§7.1 passo 5, §8.3, §8.4) |
| V3 | REALIZZABILE CON AVVERTENZA | musica, isolamento e ritorno nei due sensi con `T` = chi chiama e `T` = `;1`; `stop_bridge_moh` prima di togliere `T` (§8.2) |
| V4 | REALIZZABILE CON AVVERTENZA | `ChannelUserevent` identico a quello di `UserEvent()` (anche `eventname` in `userevent`), solo all'app degli eventi; 422 se `source` non esiste più: nel click-to-call senza strada il marcatore manca (§7.1 passo 3) |
| V5 | REALIZZABILE CON AVVERTENZA | interno, catena del ring group (3 passi), cellulare (`mob_`) e click-to-call risolti; mentre squilla il `;2` riporta il lato opposto, dopo un REFER la variabile manca (404): regola in più nel §6.1 |
| V6 | REALIZZABILE | consultazione, completamento e annullamento con audio nei due sensi |
| V7 | REALIZZABILE | BYE al chiamato, chi chiama resta nel bridge e in Stasis |
| V8 | REALIZZABILE | `DIALPLAN_EXISTS` segue `include` e pattern; `Hangup(1)` senza squillo |
| V9 | REALIZZABILE | dieci fixture registrate |

## 18. Prova end-to-end: sezione f4e

Su debian-12 e alpine-3.22, dopo la `f4d`, chiedendo solo la `16c` (`[f4e]=16c`). Usa gli
aiuti esistenti (`sipp_relay`, `v1`, `ari_curl`, `vmphone.py` con `f4d_ctl`/`f4d_call` o i loro
equivalenti `f4e_`, il client `f4c-ws.py`, che la sezione riscrive se la `f4c` è saltata).
Diagnostica stampata **prima** di ogni `check`; i token non compaiono mai nel log.

1. **Preparazione**: interni 156, 157 e 158 (telefoni sulle porte 5115, 5116 e 5117, verificati
   liberi), applicazioni `f4e-crm` (`CallControl: Scrittura`, `ActiveCalls: Elenco`,
   `Cdr: Lettura`) e `f4e-lettore` (`ActiveCalls: Elenco`); client di eventi con `f4e-crm`.
2. **Permessi e contratto**: `GET /api/v1/permissions/modules` contiene `CallControl`;
   l'OpenAPI ha le nove rotte; `POST /api/v1/calls` senza token 401, con `f4e-lettore` 403;
   `to` non valido 422 su `to`; interno inesistente 422 su `extension`; `id` inventato 404.
3. **Click-to-call verso l'esterno**: `POST /api/v1/calls {"extension":"156","to":"0699887756"}`
   → 202 con `id`; il telefono di 156 squilla con il CallerID `0699887756`, risponde; il
   provider riceve l'INVITE con il CallerID in uscita di 156; `bridge show all` ha il bridge
   `ygg-call-ygg-c2c-…`; `GET /api/v1/calls/{id}` → `talking`, `origin` `click_to_call`; il
   client vede `call.started` (caller 156), `call.ringing`, `call.answered` con lo stesso `id`.
4. **Attesa**: `hold` per 156 → 200 `held_by` 156; `bridge show all` ha `ygg-hold-…` con il
   canale verso il provider, e il provider riceve RTP (musica); `call.held` con `party` 156;
   `resume` → `call.resumed`; un secondo `resume` → 409 `not_held`.
5. **Cieco**: `transfer {"extension":"156","to":"157","mode":"blind"}` → 202; 157 squilla e
   risponde; 156 riceve il BYE; `call.transferred` `blind` con `step.from` 156 e `step.subject`
   157; il provider parla con 157 attraverso il bridge del server.
6. **Riaggancio**: `DELETE /api/v1/calls/{id}` → 204; 157 e il provider ricevono il BYE;
   `call.ended`; il record dello storico ha `caller` 156, i passi `click_to_call` e
   `transfer`; nessun `ygg-` rimasto in `bridge show all` né in `core show channels`.
7. **Assistito su una chiamata del telefono**: 157 chiama 158, che risponde; `transfer` per 158
   verso 156 `attended` → 202, `call.held` (`party` 158); 156 squilla con il CallerID di 158 e
   risponde; `complete` → 200; 158 riceve il BYE; 157 parla con 156; `call.resumed` e
   `call.transferred` `attended`.
8. **Annullamento**: nuova chiamata 157 → 158; `transfer` per 158 verso 156 `attended`; 156
   rifiuta (486) → annullamento automatico, `call.resumed`, 157 e 158 di nuovo in linea;
   `GET /api/v1/calls/{id}` → `talking`, `held_by` `null`.
9. **Click-to-call senza strada e senza risposta**: verso un numero che la classe di 156 non
   permette → 156 non squilla, `call.ended` con `outcome` `failed`; verso 157 con 156 che non
   risponde → `call.ended` con `outcome` `no_answer` dopo 30 s (con il telefono che rifiuta
   subito il caso dura meno: il telefono risponde 486).
10. **Non controllabile**: chiamata servita dal ripiego (server fermo con `kill -STOP` come la
    f4d caso 8, `kill -CONT` in una `trap`) → `hold` → 409 `call_not_controllable`.
11. **Riservatezza**: nessun numero esterno nelle righe dei moduli `calls` e `call_control` del
    log del servizio; le voci d'audit `calls.*` non contengono `0699887756`.

Le 16x e la f4d restano invariate: giro completo senza `E2E_SECTIONS` su debian-12 e
alpine-3.22.

## 19. Documenti

README (comandi sulle chiamate: modello a due lati, click-to-call, attesa, trasferimenti, limiti),
packaging/README (sezione `f4e`, prova `spike-call-commands`), resoconto del Task 1, JOURNAL,
STATE (prossima azione: pezzo 6), roadmap (Fase 4: pezzo 5 chiuso), ADR-0006 con una nota datata
se la prova cambia un punto. La scomposizione si tocca solo se cambia il perimetro di un pezzo
successivo (pezzi 10 e 11 usano `CallScope::Only`).

## 20. Lasciato a chi costruisce

Testo esatto dei context (purché nomi, passi e ordine restino), struttura interna della sessione
(per esempio una sottomacchina per i comandi dentro `CallSession`), nomi dei tipi interni non
citati nel piano, forma dello script della prova, classe di musica d'attesa del tenant se le
impostazioni ne hanno una, nomi dei test non elencati nel piano.

## 21. Approcci considerati

### 21.1 Click-to-call

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | originate del solo `PJSIP/{slug}-{A}`, poi `continue` del canale risposto nel context delle rotte di `A` | il chiamante è un canale vero, passa da `sys_dial` come una chiamata dal telefono | squilla un solo contatto (non tutti i telefoni, non la postazione occupata); il server deve conoscere il context della classe |
| **B** | due gambe del server: un `Local` d'anello che fa squillare i telefoni di `A` (`phone_steps`), poi una gamba verso `D` che esce come `A` (`sys_cmdas_`) | squilla come un membro di ring group (tutti i telefoni, postazione); classe, CallerID e regole dal dialplan; la chiamata nasce già nel bridge del server | due `Local` in più; il collettore impara le gambe nuove |
| C | originate di un `Local` il cui `;1` esegue il dialplan delle rotte | nessun bridge da creare | il `;1` è un `Local`: `sys_dial` fa il `Dial()` classico e la chiamata non è controllabile, salvo un'eccezione nella regola «solo il canale vero» del pezzo 4 (rischio di ricorsione) |

Scelta: **B**.

### 21.2 Attesa

| | Cosa | Pro | Contro |
|---|---|---|---|
| **a** | lato opposto in un bridge `holding` del server con la musica sul bridge | le due parti sono separate per costruzione; ritorno semplice; nessun generatore sul canale mentre è in un bridge | due spostamenti per attesa; un bridge in più |
| b | musica sul canale (`POST /channels/{id}/moh`) e `mute` dei due lati nel bridge principale | nessuno spostamento | quattro stati da tenere coerenti; musica e audio del bridge sullo stesso canale (comportamento da provare) |
| c | `POST /channels/{id}/hold` (indicazione al canale) | come un telefono | dipende dal driver; con un `Local` la musica la decide l'altro capo; chi mette in attesa resta udibile |

Scelta: **a** (b è il ripiego di V3).

### 21.3 Trasferimenti

| | Cosa | Pro | Contro |
|---|---|---|---|
| **a** | gambe di consultazione del server nello stesso bridge, verso `sys_cmdtr_`/`sys_cmdas_` dell'interno che trasferisce | un solo meccanismo per cieco e assistito, da entrambi i lati; la chiamata resta nel bridge del server, con lo stesso `linkedid`, e resta controllabile | una gamba `Local` in più per trasferimento |
| b | `continue` del trasferito nel dialplan della destinazione | nessuna gamba nuova | vale solo se il trasferito è chi chiama (il chiamato è dietro il `;2`, fuori da Stasis); dopo, la chiamata non è più del server |
| c | far mandare al telefono un REFER | identico al trasferimento dal telefono | ARI non lo offre per un canale in un bridge del server; resterebbe un trasferimento di Asterisk |

Scelta: **a**.

### 21.4 Come i comandi arrivano a eventi e storico

| | Cosa | Contro |
|---|---|---|
| **a** | evento utente ARI `YggStep` dal server, letto come i marcatori del dialplan | una prova su Asterisk (V4) |
| b | evento sintetico iniettato nel flusso degli eventi ARI dentro il processo | un'istantanea di canale costruita dal server; due fonti di verità |
| c | tipi di evento nuovi (`call.click_to_call`, …) | nuovi tipi nella v1 senza bisogno: `call.held` e `call.transferred` dicono già tutto |

Scelta: **a** (b è il ripiego di V4).

## 22. Review Focus

1. **Parte isolata**: un errore ARI a metà di attesa, cieco o assistito lascia una parte nel
   bridge d'attesa senza ritorno, o un bridge senza canali. Atteso: ritorno allo stato di prima
   o chiusura della chiamata (§11.2), mai una parte con la musica per sempre; riconciliazione
   del §11.3.
2. **Chiusura in cascata sbagliata**: la fine del lato di chi trasferisce, della consultazione o
   del lato in attesa chiude l'intera chiamata come faceva `Talking` del pezzo 4. Atteso: solo
   le transizioni del §11.2.
3. **Ambito e tenant**: un `id` di un altro tenant, un'applicazione senza `CallControl`, un
   interno di un altro tenant nel corpo, uno slug prefisso (`acme`, `acme-100`). Atteso: 404 o
   403 o 422, nessuna azione ARI.
4. **Classe aggirata**: click-to-call o trasferimento verso un numero che il telefono
   dell'interno non può chiamare. Atteso: nessuna uscita (strada di `sys_cmd_` uguale a quella
   del telefono, `DIALPLAN_EXISTS` prima dello squillo).
5. **Storico ed eventi**: `caller` del click-to-call, passo `transfer` di un trasferimento
   dall'API uguale a quello del telefono, nessun `call.started` per le gambe nuove, nessun
   numero nei marcatori, nell'audit e nei log.

## 23. Scelte prese in autonomia

1. Ruling: due lati nel bridge del server, e i comandi spostano solo canali del server — una
   chiamata fatta dal telefono, una dal provider e un click-to-call si controllano allo stesso
   modo, e i telefoni dietro i `;2` non si toccano mai — costo: la risoluzione delle parti
   legge `BRIDGEPEER` a ogni comando (V5).
2. Ruling: click-to-call con una gamba d'anello `Local` verso i telefoni dell'interno e una gamba
   verso il numero che esce come l'interno (approccio B) — squilla come un membro di ring group,
   classe e CallerID restano del dialplan, la chiamata è controllabile da subito — costo: due
   `Local` in più e regole nuove nel collettore.
3. Ruling: `sys_cmd_{n}` (instradamento), `sys_cmdtr_{n}` (cieco: `YGG_CALLER` e
   `YGG_OUT_CID` dell'interno, CallerID del trasferito) e `sys_cmdas_{n}` (identità e
   registrazioni dell'interno) — un interno chiamato vede il trasferito come con un REFER,
   regole delle rotte e CallerID verso l'esterno restano quelli dell'interno che trasferisce,
   l'assistito e il click-to-call fanno vedere l'interno — costo: tre context per interno nel
   dialplan.
4. Ruling: controllo della strada nel context d'anello con `DIALPLAN_EXISTS` prima dello squillo
   — un numero non permesso non fa squillare il telefono; ARI non valuta la funzione senza un
   canale, quindi la v1 risponde 202 e l'esito arriva da eventi e storico — costo: nessun 422
   immediato per un numero senza rotta.
5. Ruling: attesa con un bridge `holding` del server — parti separate per costruzione — costo:
   due spostamenti per attesa; ripiego b se V3 fallisce.
6. Ruling: trasferimenti come gambe di consultazione del server, anche il cieco — un solo
   meccanismo, la chiamata resta controllabile e con lo stesso `linkedid` — costo: un `Local` in
   più per trasferimento.
7. Ruling: marcatori dei comandi come eventi utente ARI `YggStep` — collettore e inseguitore li
   leggono come quelli del dialplan, nessun tipo di evento nuovo — costo: una prova (V4) e un
   ripiego in memoria.
8. Ruling: nessun tipo di evento nuovo; click-to-call senza `call.ringing` per lo squillo
   dell'interno — `extension.state` lo dice già e la v1 resta compatibile — costo: un client che
   vuole sapere che il proprio telefono squilla per un click-to-call guarda lo stato
   dell'interno.
9. Ruling: modulo `CallControl` con `Elenco`, `Lettura`, `Scrittura`; seed 11 come
   `Applications` — permesso dedicato chiesto dalla scomposizione — costo: un modulo in più nel
   catalogo.
10. Ruling: un'applicazione con `CallControl: Scrittura` agisce su tutti gli interni del tenant;
    l'ambito `Only` per i pezzi 10 e 11 — i permessi del pezzo 2 sono per modulo — costo: un CRM
    di un solo reparto vede tutto; restrizione per interni nel backlog.
11. Ruling: `extension` obbligatorio nei comandi con l'ambito `All` — con due interni nella
    chiamata il server deve sapere per chi agisce (chi mette in attesa, chi trasferisce) —
    costo: un campo in più nel corpo.
12. Ruling: `id` della chiamata = `linkedid`, `ygg-c2c-{k}` per il click-to-call — lo stesso
    `id` di eventi e storico — costo: un `linkedid` non numerico (già successo con il paging).
13. Ruling: limiti del click-to-call (1 per interno, 10 per tenant) — un errore di un CRM non
    fa squillare tutti né chiama in raffica — costo: un 409 per chi lancia più click-to-call
    insieme dallo stesso interno.
14. Ruling: un errore a metà di un comando riporta allo stato di prima o chiude la chiamata —
    meglio una chiamata chiusa che una parte isolata — costo: in un caso raro la chiamata cade.
15. Ruling: completamento automatico se chi trasferisce riaggancia durante la consultazione,
    annullamento automatico se la consultazione finisce — è il comportamento del trasferimento
    assistito di Asterisk — costo: chi voleva annullare riagganciando deve usare `cancel`.
16. Ruling: riconciliazione che riprende chi è in attesa e annulla le consultazioni interrotte —
    dopo un riavvio nessuno ricorda chi aveva messo in attesa — costo: una consultazione in
    corso durante un riavvio del server si perde.
17. Ruling: 16l caso 11 resta una differenza accettata — il tratto gira sul telefono dietro il
    `;2`, fuori dalla portata del server, e l'AMI è spento — costo: anche il cieco dall'API di
    chi chiama lascia aperto il tratto a richiesta; backlog della Fase 11.
18. Ruling: nessuna vista nuova nel pannello e nella TUI — i comandi dell'utente sono la Web CTI
    (pezzo 11), quelli dell'operatore la console (Fase 7) — costo: in questo pezzo i comandi si
    provano solo da API.
19. Ruling: audit senza numeri — l'`id` collega audit e storico, che ha già i mascheramenti —
    costo: per sapere chi ha chiamato un numero si incrocia con lo storico.
20. Ruling: prova su Asterisk come Task 1, con un ripiego per ogni voce salvo V6 e V7 — è la sola
    parte che i test Rust non coprono e il pezzo 4 l'ha già fatto così — costo: un task senza
    codice di prodotto prima degli altri.
21. Ruling (builder check): le chiamate del pezzo 4 si registrano già allo squillo, e il
    riaggancio di una chiamata che squilla chiude anche chi chiama — si deve poter chiudere una
    chiamata in squillo — costo: cambia il momento della registrazione del pezzo 4 (test di
    `calls_app` aggiornati) e il riaggancio interrompe ring group e trunk di riserva.
22. Ruling (builder check): richieste con una scadenza di 5 s, scartate se scadute; audit anche
    per un comando finito dopo il 503 — un 503 vuol dire «non fatto» e un nuovo tentativo non
    raddoppia — costo: un campo in più nella richiesta.
23. Ruling (builder check): le registrazioni avviate sul `;2` di una gamba continuano dopo un
    trasferimento anche senza l'interno — come le registrazioni di rotta e trunk di oggi; ARI non
    ferma un `MixMonitor` — costo: in quei casi si registra una conversazione senza l'interno
    che ha la regola; scritto nel README.
24. Ruling (builder check): un REFER dal telefono durante un comando sostituisce il canale nel
    suo ruolo, senza interrompere il comando — è quello che Asterisk fa già nel bridge — costo:
    due righe in più nella macchina a stati.
25. Ruling: interni 156, 157 e 158, porte 5115-5117, numero esterno `0699887756` nella f4e —
    accanto a quelli della f4d e da verificare liberi — costo nullo.
