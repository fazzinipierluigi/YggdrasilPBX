# Chiamate degli interni in Stasis (Fase 4, pezzo 4) — spec

Data: 2026-12-10. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 4 — Chiamate degli interni in Stasis (ADR nuova)». Decisione: **ADR-0005** in
`docs/progress/DECISIONS.md`. Parte da `develop` dopo il merge del pezzo 3
(`feat/phase4-events`, già in `develop`) e dopo i commit di questa spec e del suo piano; branch
`feat/phase4-stasis-calls`. Nessuna migrazione, nessun seed, nessuna collezione nuova, nessuna
rotta v1 nuova. Sezione di prova **f4d**.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
progettista, segnate **[scelta mia]** e raccolte in fondo nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Il pezzo 5 deve mettere in attesa e trasferire dall'API **ogni** chiamata di un interno, anche
quella fatta dal telefono; il pezzo 11 lo fa dalla Web CTI. Oggi il collegamento lo fa `Dial()`
nel dialplan, in un bridge che il server non vede: ARI fuori da Stasis sa solo riagganciare e
originare, e l'AMI è spento per scelta. Questo pezzo fa passare il collegamento per
un'applicazione Stasis del server, **senza cambiare nulla di ciò che sentono e vedono telefoni e
chiamanti**, e senza cambiare lo storico chiamate né gli eventi del pezzo 3. Il pezzo non dà
ancora comandi: prepara il terreno, e la sua prova è che tutto resta uguale e che ogni chiamata
ha un bridge del server.

Successo: una chiamata da 152 a 153, una dal provider a 152 e una da 152 verso l'esterno stanno,
mentre parlano, in un bridge `mixing` creato dal server (`ygg-call-…`), con squilli, CallerID,
BLF, codici, registrazioni, storico ed eventi identici a quelli di prima; le sezioni 16x restano
verdi; con il server fermo le chiamate funzionano lo stesso.

## 2. Obiettivi

1. **Applicazione Stasis `yggdrasil-calls`**: il server crea il bridge di ogni chiamata e
   chiama i destinatari, al posto di `Dial()` (ADR-0005).
2. **Dialplan**: ogni `Dial(D,T,O)` del dialplan di un tenant diventa un `Gosub` della
   subroutine `tenant-{slug}-sys_dial`, che passa per Stasis solo dal canale vero di chi chiama;
   la gamba del server esegue lo stesso `Dial(D,T,O)` nel context `tenant-{slug}-sys_dleg`. La
   decisione «chi chiamare», le opzioni e i rami dopo il `Dial()` non cambiano.
3. **Ripiego**: `Dial()` classico se l'applicazione non è connessa, se il server non risponde
   entro 3 secondi o se lascia il canale senza gestirlo; riconciliazione alla riconnessione.
4. **Storico ed eventi invariati**: lo stesso record dello storico e gli stessi eventi `call.*`
   per una chiamata servita da Stasis e per la stessa chiamata servita dal `Dial()` classico.
5. **Comportamento invariato** verso telefoni e chiamante: squilli, BLF, CallerID,
   registrazione, nome dalla rubrica, musica d'attesa, codici di risposta.
6. **Registro delle chiamate in Stasis** (`CallRegistry`) per i pezzi 5 e 11: per ogni chiamata
   il bridge, il canale di chi chiama e la gamba.
7. **Prova end-to-end** `f4d` su debian-12 e alpine-3.22, e le 16x invariate su entrambi.

## 3. Non obiettivi (questo pezzo)

- **Comandi** (click-to-call, riaggancio, attesa, trasferimento dall'API): pezzo 5.
- **Code** (`Queue()` di `app_queue`): restano come oggi, fuori da Stasis (§6.1) **[scelta mia]**.
- **Servizi già in Stasis** (`yggdrasil-services`, `yggdrasil-record`): invariati.
- **Interruttore** per spegnere il passaggio da Stasis: nessuno (Ruling 12).
- **Tipi di evento nuovi**, viste nel pannello o nella TUI, rotte v1: nessuno.
- **Controllo delle chiamate servite dal ripiego**: restano non controllabili dall'API.

## 4. Anti-obiettivi

- Un telefono o un chiamante che nota la differenza: uno squillo in meno, un 183 o un 200 OK
  in momenti diversi, un CallerID o un nome diverso, un BLF che non si accende, un codice SIP
  diverso, una registrazione che non parte.
- Una chiamata che fallisce perché il server è lento, fermo, si aggiorna o si riconnette.
- Un record dello storico o un evento `call.*` diverso a seconda della strada.
- Due bridge del server per la stessa conversazione, o una ricorsione `Stasis` → gamba →
  `Stasis`.
- Il server che costruisce o legge una stringa di `Dial()`: la stringa resta del dialplan.
- Numeri di telefono nei log del server.

## 5. Stato attuale (dal codice del pezzo 3)

- **Dialplan** (`crates/yggdrasil-telephony/src/config_gen*.rs`): 19 `Dial(` nel codice
  generatore. Interni in `extension_exten` (Fase 1, contatti multipli con `YGG_DIAL`,
  postazione con l'etichetta `(dial)`, cellulare `&Local/…@tenant-{slug}-mob_{n}`, timeout della
  casella vocale, opzioni delle registrazioni con `rec::dial_tail`); membri di ring group e coda
  con `phone_steps`; ring group (`Dial(Local/m{i}@…)`, tutti, in ordine, a memoria);
  follow-me; rotte in uscita (`outbound_route_context`, tentativi a catena con
  `trunk_try`, `DIALSTATUS` e `HANGUPCAUSE`); filtro segretaria; ritorno dal parcheggio. Opzioni
  in uso: `U()` (conferma, registrazione del chiamato, risposta del membro), `b()` (gruppo di
  canali del trunk), `A()` (avviso), `X`/`x` (tasto `*1`). Variabili ereditate scritte dal
  dialplan: `__DYNAMIC_FEATURES`, `__TOUCH_MIXMONITOR`, `__TOUCH_MIXMONITOR_FORMAT`,
  `__TOUCH_MIXMONITOR_MESSAGE_START`, `__TOUCH_MIXMONITOR_MESSAGE_STOP`,
  `__TOUCH_MIXMONITOR_PREFIX`, `__YGG_FM_EXT`, `__YGG_FM_OUT`, `__YGG_REC`, `__YGG_REC_TRUNK`,
  `__YGG_XCLASS`. Hint `PJSIP/{slug}-{n}[&Custom:yggat-…]`.
- **Applicazioni Stasis**: `yggdrasil-services` (`SERVICES_APP`, servizi di chiamata con
  dispatcher, sessioni, riconciliazione: `crates/yggdrasil-server/src/call_services/`) e
  `yggdrasil-record`; ogni applicazione ha il suo WebSocket (`yggdrasil_ari::stasis`). Il
  modello di ingresso con ripiego esiste già: `SERVICE_FALLBACK_VAR`, `TIMEOUT(absolute)` prima
  di `Stasis()`, `GotoIf` su `STASISSTATUS=FAILED` (`config_gen_services.rs::stasis_steps`).
- **ARI**: `ServicesAri` (answer, hangup, ring, bridge, `continue`, variabili, `originate_to_app`
  con `originator`, `channels`, `bridges`); nessuna `POST /channels/create` né
  `POST /channels/{id}/dial`. `StasisEvent::{Start, End, Answered, Destroyed, Transfer, …}`.
- **Prova del 2026-11-24** (`docs/progress/tasks/2026-11-24-prova-ari-servizi.md`, Asterisk
  22.11): `TIMEOUT(absolute)` prima di `Stasis()` scade e esegue `T`, si annulla da ARI con
  `TIMEOUT(absolute)=0`; un REFER dal bridge `mixing` dell'app sostituisce chi trasferisce con
  un `Local` (`StasisStart` con `replace_channel`); i bridge e i canali restano vivi con il
  WebSocket chiuso e alla riapertura non arriva nessun riepilogo.
- **Storico** (`cdr::collector`): raggruppa per `linkedid`; riconosce le gambe interne dal
  context dei `Local` (`is_app_leg`: `rg_`, `fm_`, `sf_`, `ext_out`, `sys_agent`,
  `sys_svcring`); l'interno chiamato da `dialed_extension` (applicazione `Dial`, context
  `tenant-…`, exten di cifre del canale che chiama). Fixture ARI reali in
  `crates/yggdrasil-server/tests/fixtures/cdr/*.jsonl`.
- **Eventi** (pezzo 3): `events::calls::CallTracker` tiene un secondo `Collector`; lo stato
  degli interni viene dai canali `PJSIP/{slug}-{n}` e dagli endpoint.
- **Chiamate attive**: `tenant_of` riconosce solo i canali `PJSIP/…`; i `Local` sono visibili
  solo alla piattaforma.

## 6. Quali chiamate e come

### 6.1 Perimetro

Passa da Stasis **ogni `Dial()` del dialplan di un tenant eseguito da un canale che non è
`Local`**: chiamate fra interni, in entrata verso un interno (da DID, rotta, IVR, orario,
destinazione di «nessuna risposta»), in uscita verso un trunk, ring group, follow-me, filtro
segretaria, ritorno dal parcheggio, verso telefoni, postazioni, cellulari o numeri esterni.
La regola è nel dialplan (`CHANNEL(channeltype)`), non nel generatore sito per sito
**[scelta mia]**: un solo bridge del server per chiamata, sul canale vero, e nessuna
ricorsione, perché la gamba del server è un `Local` e un `Local` fa il `Dial()` classico.

Restano fuori: `Queue()` (le code), voicemail, IVR, codici di servizio, i servizi in
`yggdrasil-services` e `yggdrasil-record`. Una chiamata in coda o in un servizio si controlla
come oggi.

### 6.2 Flusso (strada normale)

1. Il dialplan di chi chiama arriva al punto del `Dial()` e fa
   `Gosub(tenant-{slug}-sys_dial,s,1(<destinazioni>,<timeout>,<opzioni>,${CONTEXT},${EXTEN}))`.
2. La subroutine scrive su chi chiama `YGG_SC_DIAL`, `YGG_SC_TIMEOUT`, `YGG_SC_OPTIONS`,
   `YGG_SC_ORIGIN` (`<context>,<exten>`), azzera `YGG_SC_HANDLED` e `SHARED(YGG_SC_RESULT)`, scrive
   `TIMEOUT(absolute)=3` ed entra in `Stasis(yggdrasil-calls,dial,{slug})`.
3. Il server riceve `StasisStart` e per **prima cosa** scrive `TIMEOUT(absolute)=0` sul
   canale. Solo se questa scrittura riesce (204) continua; altrimenti abbandona (il canale è
   già uscito per `T`). Poi azzera `SHARED(YGG_SC_RESULT)` di chi chiama, perché un esito
   rimasto da un `Dial` precedente dello stesso canale non valga (se la scrittura fallisce,
   ripiego). Il dialplan lo azzera anche lui (passo 2), come seconda difesa per un server
   ripartito.
4. Il server controlla che `{slug}` sia un tenant attivo e che, per un canale `PJSIP/…`,
   `tenant_of` dia lo stesso slug; altrimenti `continue` senza `YGG_SC_HANDLED` (ripiego).
5. Crea il bridge `mixing` `ygg-call-{uniqueid}` e vi aggiunge chi chiama, ancora senza
   risposta.
6. Crea la gamba: `POST /channels/create` con
   `endpoint=Local/{uniqueid}@tenant-{slug}-sys_dleg/n`, `app=yggdrasil-calls`,
   `appArgs=leg,{slug}`, `channelId=ygg-leg-{uniqueid}`, `otherChannelId=ygg-leg-{uniqueid}-2`,
   `originator={id di chi chiama}` (il `linkedid` passa alla gamba). La aggiunge al bridge e la
   chiama con `POST /channels/ygg-leg-{uniqueid}/dial` (`caller` = chi chiama, nessun timeout:
   il tempo di squillo è del `Dial()` interno).
7. Il `;2` della gamba esegue `tenant-{slug}-sys_dleg` (§7.2): importa CallerID e variabili
   ereditate da chi chiama, poi `Dial(${YGG_SC_DIAL},${YGG_SC_TIMEOUT},${YGG_SC_OPTIONS})` letti
   con `IMPORT`. Squilli, 180, 183 e audio iniziale passano dal `;2` al `;1` e, attraverso il
   bridge, a chi chiama.
8. **Risposta**: il `;1` va `Up`; il server risponde a chi chiama (se il bridge non l'ha già
   fatto) e registra la chiamata nel `CallRegistry`. La conversazione è nel bridge del server.
   Il server scrive anche `SHARED(YGG_SC_RESULT)=ANSWER,16` su chi chiama (nota del
   2026-12-10): se la chiamata finisce senza che il `;2` scriva il suo esito (il chiamato
   trasferisce alla cieca e il trasferito finisce mentre il server è giù), la riconciliazione
   trova `ANSWER` e chiude chi chiama invece di richiamare la destinazione. Se la scrittura
   fallisce, la chiamata prosegue.
9. **Fine dopo la risposta**: chi riaggancia per primo chiude la sua parte; il server chiude
   l'altra (`DELETE /channels/{id}`, motivo `normal`) e distrugge il bridge.
10. **Nessuna risposta** (occupato, non raggiungibile, nessuna risposta, congestione): il `Dial()`
    del `;2` torna, il `;2` scrive `SHARED(YGG_SC_RESULT,${YGG_SC_FROM})=${DIALSTATUS},${HANGUPCAUSE}`
    e riaggancia; il server vede la gamba distrutta, distrugge il bridge, legge
    `SHARED(YGG_SC_RESULT)` da chi chiama e scrive `DIALSTATUS`,
    `YGG_DIALCAUSE` e `YGG_SC_HANDLED=1`, poi `continue`. La subroutine fa `Return()` e il
    dialplan di chi chiama prosegue come dopo un `Dial()`: voicemail, `Busy()`, trunk
    successivo, `Hangup()`. Nessun `RemoveFromBridge` di chi chiama (nota del 2026-12-10):
    distruggere il bridge ne toglie già chi chiama, che resta nell'applicazione; con chi chiama
    già uscito un `RemoveFromBridge` darebbe un 404 da gestire, e un `DestroyBridge` fallito non
    ferma la lettura dell'esito. Con l'esito `ANSWER` (risposta di cui l'evento è andato perso)
    chi chiama viene chiuso, senza `continue`, come dopo una conversazione (§8.2).
11. **Chi chiama riaggancia mentre squilla**: il server chiude la gamba; il `Dial()` interno
    annulla gli squilli come oggi.

### 6.3 Trasferimenti e attesa dal telefono

- **Il chiamato trasferisce** (REFER cieco o assistito, il caso delle 16x e della f4c): il
  chiamato è nel bridge di Asterisk del `Dial()` interno con il `;2`. Il trasferito è il `;2`,
  che esegue il dialplan della destinazione; lì il `Gosub` vede un `Local` e fa il `Dial()`
  classico. Chi chiama resta nel bridge del server con il `;1` e parla con la destinazione.
- **Chi chiama trasferisce** (è nel bridge del server): Asterisk mette nel bridge un `Local`
  al posto suo (`StasisStart` con `replace_channel`, prova del 2026-11-24, c1 e c2). Il server
  lega il canale nuovo alla sessione della chiamata al posto di chi chiama e **chiude chi ha
  trasferito** (nota del 2026-12-10, f4d caso 7 bis): su Asterisk 22.11 il suo canale resta in
  Stasis, fermo in `sys_dial`, senza `StasisEnd` né `ChannelDestroyed`, mentre con il `Dial()`
  classico Asterisk lo chiude. Gamba e bridge restano; un 404 (il telefono ha già mandato il
  BYE) non è un errore. La sessione finisce quando finisce chi chiama (il canale entrato al suo
  posto) o la gamba.
- **Attesa**: il re-INVITE `sendonly` del telefono arriva come oggi (`ChannelHold`); la musica
  d'attesa la avvia il `Local` dalla parte opposta (senza `/m`), con la classe suggerita dal
  telefono, o il driver del canale nel bridge. Il server non fa nulla in questo pezzo; l'attesa
  dall'API è del pezzo 5.

### 6.4 Ripiego

| Situazione | Cosa succede | Chi lo fa |
|---|---|---|
| applicazione non connessa | `Stasis()` torna subito con `STASISSTATUS=FAILED`; `YGG_SC_HANDLED` vuota → `Dial()` classico | dialplan |
| server connesso ma fermo | dopo 3 s scade `TIMEOUT(absolute)`; l'estensione `T` di `sys_dial` azzera il limite e salta a `plain` → `Dial()` classico | dialplan |
| server che rifiuta (tenant non attivo, slug che non corrisponde, errore prima della gamba) | `continue` senza `YGG_SC_HANDLED` → `Dial()` classico | server |
| server che cade con la gamba già creata | il bridge resta in Asterisk e la conversazione continua; alla riconnessione la riconciliazione (§8.4) chiude chi è rimasto solo e completa chi aspetta un esito | server, dopo |

Il `Dial()` classico è lo stesso testo di oggi, eseguito sul canale di chi chiama dentro la
subroutine, con `YGG_DIALCAUSE` uguale a `${HANGUPCAUSE}` subito dopo (vuota se la causa è 0,
§7.1). Il registro chiamate lo ricostruisce
come oggi. Nessun rifiuto in nessun caso **[scelta mia]** (ADR-0005: aggiornamento con re-exec,
riconnessione di ARI).

Eccezione esplicita (nota del 2026-12-10): se il `continue` di chi chiama fallisce, il server
lo riprova una volta; se fallisce ancora (non con 404 o 409, che vogliono dire canale già fuori
da Stasis), riarma la guardia con `TIMEOUT(absolute)=1`, così l'estensione `T` porta al `Dial()`
classico; solo se anche questa scrittura fallisce chiude il canale, che altrimenti resterebbe in
Stasis senza guardia per sempre.

## 7. Dialplan

### 7.1 Subroutine `tenant-{slug}-sys_dial`

Argomenti: `ARG1` destinazioni, `ARG2` timeout (vuoto: nessuno), `ARG3` opzioni (vuote: nessuna),
`ARG4` context d'origine, `ARG5` exten d'origine. Il generatore scrive `ARG4` e `ARG5` come
`${CONTEXT}` ed `${EXTEN}`, valutati sul canale di chi chiama prima del `Gosub`.

```
[tenant-{slug}-sys_dial]
exten => s,1,Set(YGG_SC_HANDLED=)
 same => n,Set(SHARED(YGG_SC_RESULT)=)
 same => n,GotoIf($["${CHANNEL(channeltype)}"="Local"]?plain)
 same => n,Set(YGG_SC_DIAL=${ARG1})
 same => n,Set(YGG_SC_TIMEOUT=${ARG2})
 same => n,Set(YGG_SC_OPTIONS=${ARG3})
 same => n,Set(YGG_SC_ORIGIN=${ARG4},${ARG5})
 same => n,Set(TIMEOUT(absolute)=3)
 same => n,Stasis(yggdrasil-calls,dial,{slug})
 same => n,Set(TIMEOUT(absolute)=0)
 same => n,GotoIf($["${YGG_SC_HANDLED}"="1"]?done)
 same => n(plain),Dial(${ARG1},${ARG2},${ARG3})
 same => n,Set(YGG_DIALCAUSE=${IF($["${HANGUPCAUSE}"="0"]?:${HANGUPCAUSE})})
 same => n(done),Return()
exten => T,1,Set(TIMEOUT(absolute)=0)
 same => n,Goto(s,plain)
```

Testo esatto lasciato a chi costruisce, purché i passi, i nomi e l'ordine siano questi.

Nota del 2026-12-10: `Set(SHARED(YGG_SC_RESULT)=)` è una seconda difesa contro l'esito di un
`Dial` precedente dello stesso canale, se il server riparte prima di azzerarlo lui (§6.2,
passo 3).

Nota del 2026-12-09 (revisione del Task 2): con la causa 0 (nessuna causa, per esempio un
`Dial()` senza risposta) `YGG_DIALCAUSE` resta vuota. `Hangup(${YGG_DIALCAUSE})` diventa allora
`Hangup()`, mentre `Hangup(0)` su Asterisk 22.11 scrive
`WARNING Invalid cause given to Hangup()`. Il server scrive già vuota per l'esito illeggibile.

### 7.2 Gamba `tenant-{slug}-sys_dleg`

```
[tenant-{slug}-sys_dleg]
exten => _X.,1,Set(YGG_SC_FROM=${FILTER(0-9.,${EXTEN})})
 same => n,Set(CALLERID(all)=${IMPORT(${YGG_SC_FROM},CALLERID(all))})
 same => n,Set(CALLERID(pres)=${IMPORT(${YGG_SC_FROM},CALLERID(pres))})
 same => n,ExecIf($["${IMPORT(${YGG_SC_FROM},<V>)}"!=""]?Set(__<V>=${IMPORT(${YGG_SC_FROM},<V>)}))   ; per ogni V di LEG_INHERITED_VARS
 same => n,Set(__YGG_DIALER=${CHANNEL(name)})
 same => n,Dial(${IMPORT(${YGG_SC_FROM},YGG_SC_DIAL)},${IMPORT(${YGG_SC_FROM},YGG_SC_TIMEOUT)},${IMPORT(${YGG_SC_FROM},YGG_SC_OPTIONS)})
 same => n,Set(SHARED(YGG_SC_RESULT,${YGG_SC_FROM})=${DIALSTATUS},${HANGUPCAUSE})
 same => n,Hangup()
```

- L'exten è l'`uniqueid` di chi chiama (cifre e un punto): `IMPORT` e `SHARED` trovano il
  canale con l'`uniqueid` **[scelta mia]**; nessuna variabile passa per la creazione del canale.
- `LEG_INHERITED_VARS` (costante del generatore): `DYNAMIC_FEATURES`, `TOUCH_MIXMONITOR`,
  `TOUCH_MIXMONITOR_FORMAT`, `TOUCH_MIXMONITOR_MESSAGE_START`, `TOUCH_MIXMONITOR_MESSAGE_STOP`,
  `TOUCH_MIXMONITOR_PREFIX`, `YGG_FM_EXT`, `YGG_FM_OUT`, `YGG_REC`, `YGG_REC_TRUNK`,
  `YGG_XCLASS`. Un test fallisce se il dialplan generato scrive un `Set(__X=` o `Set(_X=` con
  una `X` fuori dall'elenco.
- `YGG_DIALER` (`DIALER_VAR`, nota del 2026-12-10): nome del `;2`, ereditato dai canali
  chiamati. Il tasto `*1` e i `DYNAMIC_FEATURES` di chi chiama valgono sul canale che esegue il
  `Dial(…,X)`, cioè sul `;2`, non su `MASTER_CHANNEL`: la subroutine `sys_recanswer` lo usa con
  `Set(EXPORT(${YGG_DIALER},__YGG_REC)=1)` e
  `Set(EXPORT(${YGG_DIALER},__DYNAMIC_FEATURES)=ygg_recdeny)`. Con il `Dial()` classico è vuota
  e quei passi si saltano. Sicurezza: la scrive solo il `;2` in `sys_dleg`, con il nome del
  proprio canale; nessun ingresso non fidato (argomenti, CallerID, header SIP) la imposta, e
  non passa fra tenant perché la ereditano solo i canali chiamati da quel `;2`.
- Le variabili dell'endpoint (`set_var`: `TRANSFER_CONTEXT`, `YGG_OUT_CID`, `YGG_OD`,
  `YGG_REC_OUT`, `YGG_SECURE_CTX`) restano sui canali dei telefoni e non servono alla gamba:
  regole delle rotte, CallerID in uscita e registrazioni si valutano prima del `Gosub`.

### 7.3 Sostituzione dei `Dial()`

- Un aiuto unico del generatore, `dial_step(destinations, timeout, options) -> String`, scrive
  `Gosub(tenant-{slug}-sys_dial,s,1(D,T,O,${CONTEXT},${EXTEN}))`; ogni sito che oggi scrive
  `Dial(` lo usa, etichette comprese (`(dial)Gosub(…)`, `(dial)` di `desk_steps`).
- `${HANGUPCAUSE}` letto dopo un `Dial()` (marcatore `trunk_try` e scelta del trunk successivo
  in `Attempts::chain`) diventa `${YGG_DIALCAUSE}`: la causa è una proprietà del canale che ARI
  non può scrivere (V5 del §17) **[scelta mia]**. `DIALSTATUS` resta.
- Nessun `Dial()` usa `g`, `G()` o `F()`: un test lo controlla, perché con queste opzioni il
  dialplan proseguirebbe sul `;2` dopo la risposta invece che su chi chiama.
- **Nota del 2026-12-09 (Task 1, V10)**: ogni `Hangup()` senza argomento dei context del tenant
  che il canale di chi chiama può raggiungere dopo il `Gosub` (fine della rotta in uscita,
  destinazione «riaggancia», fine degli exten dopo il `Dial`) diventa
  `Hangup(${YGG_DIALCAUSE})`; restano `Hangup()` gli exten `h` e le subroutine degli hangup
  handler. Con la strada di Stasis il canale di chi chiama non ha la causa del `Dial` (ARI non la
  scrive, V5) e `Hangup()` chiude con 16, che chan_pjsip manda come 603 al posto di 404 o 486
  (provato). Con il `Dial()` classico `YGG_DIALCAUSE` è la causa che il canale ha già: il codice
  resta quello di oggi. Test `hangup_keeps_dial_cause`.
- Un test (`no_bare_dial`) controlla che nel dialplan generato di un tenant con tutte le
  funzioni non ci sia `Dial(` fuori da `sys_dial` e `sys_dleg`.
- Ogni tenant ha sempre `sys_dial` e `sys_dleg`, anche senza interni.

### 7.4 Contratti per il generatore

In `yggdrasil_telephony::config_gen`: `pub const CALLS_APP: &str = "yggdrasil-calls"`;
`pub fn dial_subroutine(slug: &str) -> String` (`tenant-{slug}-sys_dial`);
`pub fn dial_leg_context(slug: &str) -> String` (`tenant-{slug}-sys_dleg`);
`pub const DIAL_GUARD_S: u32 = 3`; costanti dei nomi di variabile
(`SC_DIAL_VAR`, `SC_TIMEOUT_VAR`, `SC_OPTIONS_VAR`, `SC_ORIGIN_VAR`, `SC_HANDLED_VAR`,
`SC_RESULT_VAR`, `SC_FROM_VAR`, `DIAL_CAUSE_VAR`, `DIALER_VAR`); `pub const
LEG_INHERITED_VARS: [&str; 11]`.

## 8. Applicazione `yggdrasil-calls` nel server

### 8.1 Moduli

`crates/yggdrasil-server/src/calls/`:
- `session.rs`: la macchina a stati **pura** di una chiamata (`CallSession::on(Input) ->
  Vec<Action>`), nessun I/O.
- `runner.rs`: esegue le azioni con `ServicesAri` e trasforma le risposte in ingressi.
- `mod.rs`: `run_calls` (dispatcher: `StasisEvent` → sessione per canale, come
  `call_services::run_services`), `CallRegistry`.
- `reconcile.rs`: riconciliazione a ogni `Connected`.

Avvio in `lifecycle.rs` accanto a `yggdrasil-services`, con il WebSocket
`yggdrasil_ari::stasis` su `app=yggdrasil-calls` e il ritardo crescente di oggi. Il registro
vive in `ServicesShared` (`state.services.calls()`), come il bus del pezzo 3 **[scelta mia]**.

### 8.2 Macchina a stati

Stati (nomi del codice, `calls::session::State`): `Idle` → `Guarding` (timeout da annullare)
→ `Checking` (tenant in controllo) → `Ringing` (bridge e gamba richiesti, la gamba squilla) →
`Talking` → `Closed`; più `Resulting` (esito da applicare) e `Abandoned`.

| Ingresso | Stato | Azioni |
|---|---|---|
| `Start { caller, args: ["dial", slug] }` | — | `ClearGuard(caller)` |
| `GuardCleared` | `Guarding` | `SetVar SHARED(YGG_SC_RESULT)=` vuota (nota 2026-12-09: azzera l'esito di un `Dial` precedente dello stesso canale; se fallisce, ripiego), `CheckTenant`; poi `CreateBridge`, `AddToBridge(caller)`, `CreateLeg`, `AddToBridge(leg)`, `DialLeg` |
| `GuardFailed` (404/409) | `Guarding` | nessuna; `Abandoned` |
| `TenantRejected` o errore ARI prima di `DialLeg` | qualsiasi prima di `Ringing` | `DestroyBridge` se creato, `HangupLeg` se creata, `Continue(caller)` senza `YGG_SC_HANDLED` |
| `LegAnswered` | `Ringing` | `Answer(caller)` (idempotente; se fallisce si prosegue), `Register`, `SetVar SHARED(YGG_SC_RESULT)=ANSWER,16` in un lotto di chiusura (§6.2 passo 8) |
| `LegDestroyed` | `Ringing` | `DestroyBridge`, `ReadResult(caller)` (niente `RemoveFromBridge`, §6.2 passo 10) |
| `Result(status, cause)` | `Resulting` | `SetVar DIALSTATUS`, `SetVar YGG_DIALCAUSE` (vuota se la causa è `0`, come il dialplan dopo il `Dial()` classico), `SetVar YGG_SC_HANDLED=1`, `Continue(caller)` |
| `Result(ANSWER, _)` | `Resulting` | `Hangup(caller)`, senza `continue` (nota 2026-12-10: la conversazione c'è stata; un `continue` richiamerebbe il membro successivo di un ring group o di un filtro in ordine) |
| `Result` vuoto o illeggibile | `Resulting` | `DIALSTATUS=CHANUNAVAIL`, `YGG_DIALCAUSE` vuota, `YGG_SC_HANDLED=1`, `Continue` **[scelta mia]** (nota 2026-12-09: vuota e non `0`, perché `Hangup(0)` scrive un avviso e chiude con 16 come `Hangup()` vuoto) |
| `LegDestroyed` o `CallerDestroyed` | `Talking` | `Hangup` dell'altra parte, `DestroyBridge`, `Unregister` |
| `CallerDestroyed` | `Ringing` o prima | `HangupLeg` se c'è, `DestroyBridge` se c'è |
| `Transfer { channel, replaced }` | `Talking` | lega `channel` alla sessione al posto di `replaced`; se `replaced` è chi chiama, `Hangup(replaced)` in un lotto di chiusura (§6.3); gamba e bridge restano |
| `Reconnected` | qualsiasi | la sessione rilegge bridge e canali (§8.4) |

`Start` con `args[0] = "leg"` è la gamba: non apre una sessione (il dispatcher l'ha legata
prima di crearla, con l'id scelto). `Start` con argomenti sconosciuti: `continue` senza
`YGG_SC_HANDLED`.

Ogni `Continue` passa per `continue_caller` (nota del 2026-12-10): 404 o 409 vogliono dire
canale già fuori da Stasis e non c'è altro da fare; un altro errore si riprova una volta, poi
`TIMEOUT(absolute)=1`, poi `Hangup` solo se fallisce anche quella scrittura (eccezione del
§6.4).

### 8.3 ARI

- `yggdrasil-ari`: `AriClient::create_channel(&AppCreate) -> Result<String, AriError>`
  (`POST /channels/create`: `endpoint`, `app`, `appArgs`, `channelId`, `otherChannelId`,
  `originator`); `AriClient::dial(&self, channel: &str, caller: Option<&str>) -> Result<(),
  AriError>` (`POST /channels/{id}/dial`, senza `timeout`); `AriClient::remove_from_bridge`
  se manca.
- `ServicesAri` guadagna `create_channel`, `dial` e `remove_from_bridge`; il finto dei test di
  `call_services` e quello nuovo dei test di `calls` li implementano.
- Nessun nuovo `StasisEvent`: bastano `Start`, `End`, `Answered`, `Destroyed`, `Transfer`,
  `Connected`.
- Nota del 2026-12-10 (f4d): `POST /channels/create` risponde prima che la gamba sia entrata
  nell'applicazione, e un `addChannel` subito dopo può avere 422 («Channel not in Stasis
  application», circa una chiamata su sei). Solo per `AddToBridge` e solo con 422 il runner
  riprova, al più 20 volte ogni 50 ms; poi l'errore va come gli altri (ripiego). 404, 409 e
  gli altri errori non si riprovano. Due conseguenze accettate: durante i tentativi la
  sessione non legge i suoi eventi, quindi resta sorda fino a 1 s (gli eventi aspettano in
  coda e arrivano dopo); lo spegnimento interrompe i tentativi, ma non la `sleep` in corso,
  che dura al più 50 ms.

### 8.4 Riconciliazione

A ogni `Connected` del WebSocket di `yggdrasil-calls` (e all'avvio), dopo
`GET /channels` e `GET /bridges`:
- bridge `ygg-call-*` con un canale solo e nessuna sessione viva: si chiude il canale e il
  bridge; se il canale è chi chiama, anche già `Up`, si distrugge il bridge e lo si tratta
  come il caso di chi aspetta un esito (nota 2026-12-09);
- bridge `ygg-call-*` vuoto: si distrugge;
- canale di chi chiama in `yggdrasil-calls` senza bridge e senza gamba: se
  `SHARED(YGG_SC_RESULT)` ha un esito, lo si applica come al passo 10 del §6.2; altrimenti
  `continue` senza `YGG_SC_HANDLED` (ripiego);
- bridge con due canali vivi: si ricostruisce la sessione `Talking` e la si registra nel
  `CallRegistry` (il pezzo 5 potrà controllarla) se il `;1` della gamba è `Up` (o se al suo
  posto c'è un canale entrato con un trasferimento); altrimenti la gamba squilla ancora e si
  ricostruisce una sessione `Ringing` non registrata (nota 2026-12-09). Per una sessione
  `Talking` ricostruita il server scrive `SHARED(YGG_SC_RESULT)=ANSWER,16` su chi chiama, come
  alla risposta (§6.2 passo 8). Un `;1` ancora `Down` (creato e mai chiamato) non squillerà: si
  chiudono gamba e bridge e chi chiama riceve l'esito o il ripiego (nota 2026-12-10);
- `;1` di una gamba (in Stasis con `leg,{slug}`) fuori da ogni bridge e senza sessione: si
  chiude (nota 2026-12-09). Il `;2` (`ygg-leg-{uniqueid}-2`) **non viene mai chiuso** dalla
  riconciliazione: non sta in un bridge né in una sessione ed è la chiamata viva verso i
  destinatari (nota 2026-12-10);
- con l'esito `ANSWER` chi chiama viene chiuso, senza `continue` (nota 2026-12-10), come nella
  sessione (§8.2); gli altri esiti come al passo 10 del §6.2.

Prima di ogni `continue` della riconciliazione si ricontrolla che nessuna sessione possieda il
canale.

### 8.5 Registro per i pezzi 5 e 11

`CallRegistry` (`Clone + Default`, in `ServicesShared`): `calls_of(&self, tenant: &str) ->
Vec<CallHandle>` e `by_linkedid(&self, linkedid: &str) -> Option<CallHandle>`, con
`CallHandle { tenant, linkedid, bridge_id, caller_channel, leg_channel, answered: bool }`.
Solo lettura in questo pezzo; il pezzo 5 aggiunge i comandi verso la sessione.

## 9. Storico chiamate

Il registro chiamate deve dare **lo stesso record** per le due strade. Regole nuove del
collettore (`cdr::collector`), tutte in aggiunta:
1. `sys_dleg` entra in `is_app_leg`: le due gambe `Local/{uniqueid}@tenant-{slug}-sys_dleg-…`
   non sono uno squillo né una parte della chiamata.
2. Un `Dial` il cui chiamante è il `;2` di una gamba `sys_dleg` vale come un `Dial` di chi
   chiama: il passo `ring` si apre sul destinatario come oggi. L'interno chiamato
   (`dialed_extension`) viene da `YGG_SC_ORIGIN` (`ChannelVarset` sul canale di chi chiama), non
   dall'exten del `;2`.
3. Il bridge `ygg-call-*` non è un trasferimento né un parcheggio: `ChannelEnteredBridge` e
   `ChannelLeftBridge` di chi chiama e della gamba non aprono passi.
4. Un trasferimento con il `;2` come trasferito (il chiamato trasferisce) o con un `Local` al
   posto di chi chiama nel bridge del server (chi chiama trasferisce) dà il passo `transfer` di
   oggi, con `from` = interno che trasferisce e `subject` = destinazione.
5. Esito, `answered_by`, `talk_ms`: dalla risposta del destinatario (canale `PJSIP/…`), non da
   quella del `;1`.

Prova: coppie di fixture registrate nel Task 1 (§17) per la stessa scena con le due strade; il
test confronta i due record dopo aver tolto id, istanti e durate (che devono essere positivi in
entrambi). I test esistenti del collettore e di `cdr_writer` restano invariati.

Nota del 2026-12-09 (Task 3, prova sulle fixture del Task 1): due differenze vengono da
Asterisk, non dal collettore, e il collettore non le corregge.
- Dopo un `Dial()` senza risposta verso la voicemail, la causa di chiusura di chi chiama
  (`detail` del passo `hangup`) vale `16 Normal Clearing` in Stasis e `0 Unknown` con il `Dial()`
  classico. Il `Dial()` classico copia su chi chiama la causa 0 del telefono che non ha risposto;
  in Stasis il `Dial()` è del `;2`. 16 è la causa vera del BYE, quindi il collettore non la
  riscrive.
- Con il telefono occupato lo squillo dura 0 ms in Stasis (`Dial` e `BUSY` nello stesso istante)
  e 2 ms con il `Dial()` classico: è lo stesso rifiuto immediato, e non si vede.

Il test (`cdr_stasis::stasis_path_same_record`) controlla i valori esatti delle due strade e
confronta il resto.
- Gli `offset_ms` dei passi si confrontano con una tolleranza di 600 ms.
- Gli squilli paralleli entro 50 ms si confrontano a meno dell'ordine.

Nota del 2026-12-09 (16l, caso 11): differenza accettata, non corretta.
- Scena: chi chiama ha acceso il tasto `*1` e trasferisce alla cieca verso una coda (o un'altra
  destinazione) con una regola di registrazione.
- Il tratto a richiesta gira sul canale del chiamato: `automixmon` avvia `MixMonitor` sull'altro
  canale del bridge, cioè sul telefono chiamato.
- Con il `Dial()` classico entra nella coda il canale del chiamato. `StopMixMonitor()` di
  `sys_recstart` chiude il tratto e `ygg_recdeny` arriva sul suo canale.
- In Stasis il chiamato resta nel `Dial` del `;2`. Nella coda entra il `Local` messo da
  Asterisk al posto di chi chiama: `StopMixMonitor()` e `ygg_recdeny` agiscono su quel `Local`.
- Conseguenza: il tratto a richiesta resta aperto fino alla fine della chiamata, insieme alla
  registrazione della coda. Il suo marcatore `on_demand` arriva alla chiusura. Dopo il
  trasferimento il tasto `*1` del chiamato non dà il bip d'errore.
- Perché non si corregge:
  - `StopMixMonitor` agisce solo sul canale che lo esegue;
  - nessuna funzione del dialplan ferma un `MixMonitor` su un altro canale;
  - `ChannelRedirect` del chiamato romperebbe il `Dial` del `;2`;
  - l'azione AMI `StopMixMonitor` richiede l'AMI, spento per scelta (`check-security`,
    controllo 13);
  - ARI non ferma un `MixMonitor` e non esegue dialplan su un canale fuori da Stasis;
  - un `SendDTMF(*1)` verso la gamba commuta il tasto senza sapere se il tratto è aperto.
- Si riapre con il pezzo 5, se il server prende i trasferimenti, o con un modo di fermare il
  tratto da ARI.

## 10. Eventi del pezzo 3

- `call.*` nascono dallo stesso `Collector` (§9): stessi tipi, stesso `data.call`, stesso `id`
  (`linkedid`), nessun `call.started` per le gambe, nessun `call.transferred` per il bridge del
  server. Prova: `events_calls::stasis_path_same_events` sulle fixture del Task 1 (stessa
  sequenza di tipi e stessi `data.call` normalizzati per le due strade).
- `extension.state` invariato: i canali `PJSIP/{slug}-{n}` dei telefoni sono gli stessi; un
  canale `Local` non ha endpoint di tenant (`endpoint_identifier`). Prova:
  `events_extensions::local_legs_ignored`.
- `call.held`/`call.resumed`: dai `ChannelHold`/`ChannelUnhold` dei telefoni, come oggi (f4c
  caso 8 e f4d caso 6).
- Nessun tipo nuovo; `presence.*` resta riservato.

## 11. Invariato verso telefoni e chiamante

| Cosa | Perché resta uguale | Dove si prova |
|---|---|---|
| squilli, 180, tono di chiamata | il `Dial()` interno è lo stesso; 180 attraverso gamba e bridge (V1) | 16h, 16i, f4d |
| 183 e audio prima della risposta dai trunk | bridge prima della risposta (V1) | f4d caso 4 |
| BLF e hint | canali dei telefoni invariati | 16q, f4d caso 2 |
| CallerID e nome dalla rubrica verso il chiamato | `CALLERID(all)` e `pres` importati dal `;2` (V3) | 16h, 16t, f4d |
| CallerID in uscita, classi, regole delle rotte | valutati prima del `Gosub` | 16h, 16k, f4d caso 4 |
| registrazioni (regole, avviso, tasto `*1`) | `MixMonitor` sul canale di chi chiama o del chiamato come oggi; `*1` attraverso la gamba (`sys_recanswer` porta `__YGG_REC` e `__DYNAMIC_FEATURES` sul `;2` con `EXPORT(${YGG_DIALER},…)`, §7.2, nota del 2026-12-10; V8: il tratto parte sul chiamato, il marcatore `on_demand` arriva con `last` vuoto e i tratti si trovano dal `linkedid`, nota del 2026-12-09; con un trasferimento cieco di chi chiama verso una destinazione che registra il tratto resta aperto, differenza accettata in §9) | 16l, 16n |
| musica d'attesa | `Local` senza `/m` o driver del canale (V6) | f4c caso 8, f4d caso 6 |
| codici di risposta (486, 480, 404, 503, voicemail) | prodotti dal dialplan di chi chiama dopo il `Gosub`, con lo stesso `DIALSTATUS`; dopo un `Dial` fallito `Hangup(${YGG_DIALCAUSE})` al posto di `Hangup()` (nota del 2026-12-09, V10, §7.3) | 16h, 16j, f4d caso 5 |
| trasferimenti dal telefono | §6.3 (V7) | 16i, f4c caso 7, f4d caso 7 |

## 12. Sicurezza e dati

- Gli argomenti di `Stasis()` sono scritti dal generatore (`dial`, slug), mai presi dal
  chiamante; il server non legge né costruisce la stringa del `Dial()` (resta nelle variabili
  del canale, scritte dal dialplan con i `FILTER` di oggi).
- Il server accetta una sessione solo per un tenant attivo e, per un canale `PJSIP/…`, solo se
  `tenant_of` dà lo stesso slug: un dialplan manomesso non porta una chiamata nel bridge di un
  altro tenant.
- `YGG_DIALER` la scrive solo il `;2` in `sys_dleg` (§7.2): nessun ingresso non fidato la
  imposta e non passa fra tenant.
- Log: id di canali, `linkedid`, slug, stati e codici; mai numeri, nomi, CallerID.
- Controllo 13 di `check-security` (AMI spento) invariato; nessuna porta nuova.

## 13. Pannello, TUI, API

Nulla di nuovo **[scelta mia]**: non c'è niente da configurare. La pagina «Chiamate» della
piattaforma mostra anche le gambe `Local` come oggi mostra quelle di ring group e follow-me;
quella del tenant e `GET /api/v1/calls/active` non le mostrano (`tenant_of`).

## 14. Modello dati, migrazioni, backup

Niente. Sessioni e registro in memoria; dopo un riavvio la riconciliazione li ricostruisce da
Asterisk.

## 15. Valori esatti

| Voce | Valore |
|---|---|
| applicazione Stasis | `yggdrasil-calls` (`CALLS_APP`) |
| argomenti di `Stasis()` | chi chiama: `dial,{slug}`; gamba: `leg,{slug}` |
| subroutine | `tenant-{slug}-sys_dial`, exten `s`, `ARG1`-`ARG5` (§7.1), estensione `T` |
| context della gamba | `tenant-{slug}-sys_dleg`, exten `_X.` = `uniqueid` di chi chiama |
| gamba | `Local/{uniqueid}@tenant-{slug}-sys_dleg/n`; `channelId=ygg-leg-{uniqueid}`, `otherChannelId=ygg-leg-{uniqueid}-2` |
| bridge | tipo `mixing`, id `ygg-call-{uniqueid}` |
| guardia | `TIMEOUT(absolute)=3` prima di `Stasis()`; il server scrive `TIMEOUT(absolute)=0` come prima azione |
| variabili su chi chiama | `YGG_SC_DIAL`, `YGG_SC_TIMEOUT`, `YGG_SC_OPTIONS`, `YGG_SC_ORIGIN` (`<context>,<exten>`), `YGG_SC_HANDLED` (`1` dal server), `DIALSTATUS`, `YGG_DIALCAUSE` |
| esito della gamba | `SHARED(YGG_SC_RESULT)` su chi chiama = `<DIALSTATUS>,<HANGUPCAUSE>`; il server lo azzera (valore vuoto) dopo `TIMEOUT(absolute)=0`, a ogni ingresso (nota 2026-12-09), e lo azzera anche `sys_dial` (nota 2026-12-10) |
| variabili della gamba | `YGG_SC_FROM` (`uniqueid` di chi chiama), le `LEG_INHERITED_VARS` (11) e `__YGG_DIALER=${CHANNEL(name)}` (`DIALER_VAR`, nota del 2026-12-10) |
| esito alla risposta | `SHARED(YGG_SC_RESULT)=ANSWER,16` su chi chiama (nota del 2026-12-10); con `ANSWER` chi chiama si chiude |
| `addChannel` della gamba | 422 riprovato al più 20 volte ogni 50 ms (nota del 2026-12-10) |
| `dial` della gamba | `POST /channels/{leg}/dial?caller={chi chiama}`, senza `timeout` |
| fine dopo la risposta | `DELETE /channels/{id}?reason=normal` dell'altra parte |
| esito illeggibile | `DIALSTATUS=CHANUNAVAIL`, `YGG_DIALCAUSE` vuota (nota 2026-12-09: era `0`; `Hangup(0)` su Asterisk 22.11 scrive un avviso e chiude con 16) |
| riconnessione | attesa da 1 s a 30 s come `yggdrasil_ari::stasis`; riconciliazione a ogni `Connected` |
| e2e | sezione `f4d`, `[f4d]=16c` in `e2e_select`, dopo la `f4c` e prima della 17; interni 152, 153 e 154 (porte 5111, 5112 e 5113), DID `0612000152`, chiamante esterno `0699887755`, variabili e file con il prefisso `f4d_`, tutti verificati liberi nell'intero script |

## 16. Test (Rust)

- **Generatore** (`yggdrasil-telephony`): `dial_subroutine_text` (passi e ordine del §7.1);
  `dial_leg_text` (import, `LEG_INHERITED_VARS`, `SHARED`); `every_dial_goes_through_gosub`
  per ogni sito (interno semplice, contatti, postazione, cellulare, casella vocale,
  registrazioni, ring group nei tre modi, follow-me, rotta semplice e a catena, filtro,
  parcheggio); `no_bare_dial`; `no_g_or_f_options`; `inherited_vars_complete`;
  `trunk_try_reads_dial_cause`; `labels_kept` (`(dial)`); snapshot `insta` aggiornati con
  diff fatta solo di `Dial(`→`Gosub(` e dei due context nuovi.
- **Collettore e storico** (`yggdrasil-server`): `stasis_path_same_record` su ogni coppia di
  fixture; `dleg_is_app_leg`; `server_bridge_not_a_step`; `dialed_extension_from_origin`;
  `callee_transfer_via_leg`, `caller_transfer_in_server_bridge`; i test esistenti invariati.
- **Eventi**: `stasis_path_same_events`, `local_legs_ignored`.
- **Sessione** (pura): una tabella per riga del §8.2, più `guard_cleared_before_any_ari_call`,
  `no_handled_on_reject`, `result_unreadable_is_chanunavail`, `transfer_replaces_caller`,
  `leg_start_not_a_session`, `caller_hangup_while_ringing`.
- **Runner e dispatcher** (finto `ServicesAri`, come i test di `call_services`): flusso
  completo risposta, nessuna risposta, rifiuto per tenant, `GuardFailed`, errore di
  `create_channel` → `continue` senza `YGG_SC_HANDLED`, registro popolato e svuotato.
- **Riconciliazione**: i quattro casi del §8.4.
- **ARI**: `create_channel_request` e `dial_request` (percorso e query esatti) sul server
  finto di `yggdrasil-ari`.

## 17. Comportamenti di Asterisk 22.11 da provare (Task 1)

Prova su Asterisk reale, come quella del 2026-11-24, con uno script di prova in
`packaging/test/sipp/spike-stasis-calls/` e il resoconto in
`docs/progress/tasks/2026-12-10-prova-stasis-chiamate.md`. Ogni voce ha un ripiego deciso ora;
un esito che non ha ripiego ferma l'esecutore, che chiede al coordinatore.

| | Cosa | Atteso | Ripiego se fallisce |
|---|---|---|---|
| V1 | chi chiama, senza risposta, nel bridge `mixing` con la gamba: 180, 183 con audio, risposta | 180 e 183 arrivano a chi chiama con l'audio; alla risposta della gamba chi chiama riceve il 200 OK (dal bridge o dall'`answer` del server) | il server manda `ring` a chi chiama allo squillo della gamba e lo aggiunge al bridge solo dopo la risposta; l'audio prima della risposta dei trunk si perde (limite scritto in README e JOURNAL, caso 4 della f4d senza 183) |
| V2 | `T` della subroutine con il WebSocket **aperto** e l'app che non risponde | dopo 3 s `T` esegue il `Dial()` classico e la chiamata si collega | nessuna guardia: il ripiego vale solo con l'app non connessa; caso 8 della f4d tolto; limite scritto |
| V3 | `IMPORT(<uniqueid>,…)` di variabili e di `CALLERID(all)` dal `;2`; `SHARED(X,<uniqueid>)` scritta dal `;2` e letta da ARI sul canale di chi chiama | valori uguali; `GET …/variable?variable=SHARED(YGG_SC_RESULT)` restituisce l'esito | per l'esito: `GLOBAL(YGG_SC_R_<uniqueid con _>)` letta con `GET /asterisk/variable` e cancellata dal server; per `IMPORT`: il nome del canale al posto dell'`uniqueid` |
| V4 | `POST /channels/create` di un `Local` con `originator`, `channelId`, `otherChannelId`; `POST /channels/{id}/dial` senza `timeout` | `linkedid` di chi chiama sul `;1` e sul `;2`; squillo oltre 60 s senza interruzione | `timeout` esplicito uguale al timeout del `Dial()` più 10 s (letto da `YGG_SC_TIMEOUT`), o 3600 se vuoto |
| V5 | `HANGUPCAUSE` scritta da ARI su chi chiama | non ha effetto (proprietà del canale): conferma di `YGG_DIALCAUSE`; `DIALSTATUS` scritta da ARI si legge dal dialplan | nessuno (conferma il design) |
| V6 | attesa del chiamato e di chi chiama | musica d'attesa dall'altra parte; `ChannelHold` sul telefono che mette in attesa | gamba con `/m` e musica avviata dal server sul canale del bridge allo `ChannelHold` |
| V7 | REFER cieco e assistito del chiamato e di chi chiama | trasferimenti riusciti come nel §6.3; sequenze di eventi registrate | nessuno: se differisce dalla prova del 2026-11-24, ci si ferma e si chiede |
| V8 | tasto `*1` di chi chiama (`X`) attraverso bridge e gamba | il tratto registrato parte, l'hangup handler emette il suo `UserEvent` | la subroutine fa il `Dial()` classico quando `YGG_OD_DIAL` di chi chiama contiene `X` (chi chiama può registrare a richiesta): quelle chiamate non sono controllabili dall'API, limite scritto |
| V9 | variabili ereditate | le `LEG_INHERITED_VARS` arrivano al chiamato; si annota se `originator` le eredita già | nessuno (l'import esplicito resta comunque) |
| V10 | codici con la strada di Stasis: occupato (486 dal telefono e `Busy()` del dialplan), non registrato, nessuna risposta verso la voicemail | stesso codice SIP e stessi messaggi verso chi chiama del `Dial()` classico | nessuno: ci si ferma e si chiede |

**Esito della prova (nota del 2026-12-09, `docs/progress/tasks/2026-12-10-prova-stasis-chiamate.md`)**:
V1-V7 e V9 **REALIZZABILI**, nessun ripiego applicato (bridge prima della risposta con 180, 183 e
audio; guardia `T` a 3,0 s con il WebSocket aperto e 409 sulla scrittura tardiva;
`STASISSTATUS=FAILED` immediato con l'app non connessa; `IMPORT` e `SHARED` per `uniqueid`;
squillo oltre 60 s; musica d'attesa nelle due direzioni; i quattro trasferimenti; le variabili
`__` arrivano già con `originator`). V8 **REALIZZABILE CON AVVERTENZA**: il tratto del tasto `*1`
parte sul chiamato e il marcatore dell'hangup handler di chi chiama ha `last` vuoto; i tratti si
trovano dal `linkedid` come oggi, nessun ripiego. V10 **REALIZZABILE CON AVVERTENZA**: i casi
della tabella danno gli stessi codici, ma un `Hangup()` senza argomento dopo un `Dial` fallito dà
603 con Stasis (404 o 486 col `Dial()` classico); il §17 non ha ripiego e il Task 1 ha deciso
(Ruling) `Hangup(${YGG_DIALCAUSE})` nel generatore (§7.3, §11).

Il Task 1 registra anche le **coppie di fixture** (WebSocket `subscribeAll`, come
`run_events`) per la stessa scena con le due strade (la seconda con la subroutine forzata a
`plain`): interna risposta, interna senza risposta verso la voicemail, occupato, in uscita
risposta, in entrata dal trunk risposta, trasferimento cieco del chiamato, trasferimento cieco
di chi chiama, trasferimento assistito del chiamato, ring group «tutti» con due membri.
Vanno in `crates/yggdrasil-server/tests/fixtures/cdr/stasis/<scena>-{stasis,dial}.jsonl`.

## 18. Prova end-to-end: sezione f4d

Su debian-12 e alpine-3.22, dopo la `f4c`, chiedendo solo la `16c` (`[f4d]=16c`). Usa gli aiuti
esistenti (`sipp_relay`, `v1`, `ari_curl`, il client `f4c-ws.py` della `f4c`, che la sezione
riscrive se la `f4c` è saltata). Diagnostica stampata **prima** di ogni `check`.

1. **Preparazione**: interni 152, 153 e 154 (telefoni SIPp sulle porte 5111, 5112 e 5113,
   verificati liberi), DID `0612000152` verso 152, applicazione `f4d-eventi` con `ActiveCalls: Elenco` e
   `Extensions: Elenco`.
2. **Dialplan e applicazione**: `dialplan show tenant-acme-sys_dial` e `sys_dleg` esistono;
   nessun `Dial(` fuori da quei due context in `dialplan show` del tenant;
   `ari show apps` elenca `yggdrasil-calls`; `core show hint 152@…` presente.
3. **Interna risposta** 152 → 153: durante la conversazione `bridge show all` ha un bridge
   `ygg-call-…` `mixing` con il canale di 152 e un `Local/…@tenant-acme-sys_dleg`; l'hint di 153
   è `InUse`; il telefono di 153 riceve il CallerID di 152 (nome e numero dal log SIPp); record
   in `GET /api/v1/cdr` con `caller` 152, `callee` 153, `outcome` `answered`, `talk_ms` > 0; il
   client di eventi vede `call.started`, `call.ringing`, `call.answered`, `call.ended` una volta
   ciascuno, con lo stesso `id`, e nessun evento con un `Local`.
4. **In entrata e in uscita**: dal provider `0699887755` al DID di 152, risposta: bridge del
   server presente, numero esterno mascherato negli eventi come nella f4c; 152 chiama un numero
   esterno sul trunk `prov` con un UAS che manda 183 con SDP prima del 200: chi chiama riceve 183
   (salvo ripiego di V1) e 200, il provider vede il CallerID in uscita di oggi.
5. **Codici**: 153 risponde 486 → 152 riceve 486; 153 non registrato → stesso codice che la
   16h si aspetta per un interno non raggiungibile; nessuna risposta con la voicemail attiva →
   la voicemail risponde (200) e il record ha `outcome` della voicemail come oggi.
6. **Attesa**: 153 risponde e mette in attesa (`uas-hold.xml`) → `call.held` e `call.resumed`
   con `party` 153.
7. **Trasferimento**: 152 chiama 153, che risponde e trasferisce alla cieca a 154
   (`uas-refer.xml`) → `call.transferred` con `transfer: "blind"`, `step.from` 153,
   `step.subject` 154; 152 parla con 154 e la conversazione passa ancora dal bridge del server.
8. **Server fermo**: `kill -STOP` del PID di `yggdrasil`; 152 chiama 153, che risponde: la
   chiamata si collega entro 3 s più lo squillo e nessun bridge `ygg-call-` esiste; `kill -CONT`;
   il server torna a rispondere (`/health`), una chiamata successiva passa di nuovo dal bridge
   del server e il registro chiamate ha il record della chiamata servita dal ripiego (anche
   `incomplete`) con `callee` 153. Il `kill -CONT` sta in una `trap` della sezione, così un
   errore non lascia il server fermo.
9. **Riservatezza**: nessun numero esterno nelle righe del modulo `calls` del log del servizio.

Le 16x restano invariate: giro completo senza `E2E_SECTIONS` su debian-12 e alpine-3.22.

## 19. Documenti

README (architettura del flusso di chiamata: Stasis `yggdrasil-calls`, ripiego, limiti),
packaging/README (sezione `f4d`, prova `spike-stasis-calls`), `docs/progress/tasks/2026-12-10-
prova-stasis-chiamate.md` (Task 1), JOURNAL, STATE (prossima azione: pezzo 5), roadmap (Fase 4:
pezzo 4 chiuso). ADR-0005 si corregge con una nota datata se la prova o l'esecuzione cambia un
punto (per esempio un ripiego del §17 applicato). La scomposizione si tocca solo se cambia il
perimetro di un pezzo successivo.

## 20. Lasciato a chi costruisce

Testo esatto dei due context (purché nomi, passi e ordine restino), struttura interna di
`calls/`, nomi dei tipi interni della macchina a stati non citati nel piano, forma dello script
della prova, nomi dei test non elencati nel piano.

## 21. Approcci considerati

### 21.1 Chi chiama i destinatari

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | il server chiama direttamente i telefoni e i trunk (`POST /channels/create` verso `PJSIP/…`) e riproduce le opzioni del `Dial()` | nessun `Local`, il server vede ogni canale | `U()`, `b()`, `A()`, tasti, cellulare con ritardo, postazioni, contatti multipli, trunk a catena da riscrivere in ARI; la stringa del `Dial()` passa al server; rischio massimo sulle 16x |
| B | `Dial()` come oggi, poi `G()` manda le due parti in Stasis alla risposta | squillo invariato per costruzione | il bridge si rompe e si rifà, tasti persi, il server non chiama nessuno, fra squillo e risposta nessun controllo |
| **C** | il chiamante entra in Stasis al posto di ogni `Dial()`; il server crea il bridge e una gamba `Local` che esegue lo stesso `Dial()` | opzioni, squilli, codici e rami del dialplan invariati per costruzione; il server controlla le due parti del bridge; ripiego naturale (il `Dial()` classico è già lì) | due `Local` per chiamata; il collettore impara le gambe nuove; comportamenti di Asterisk da provare (§17) |
| D | Stasis all'ingresso di ogni chiamata, `Local` verso il context di oggi | un solo punto d'ingresso | i servizi che riconoscono chi chiama dal canale vedono un `Local`; `Busy()` nel `Local` non arriva al chiamante |

Scelta: **C**.

### 21.2 Ripiego

| | Cosa | Pro | Contro |
|---|---|---|---|
| **a** | `Dial()` classico (app non connessa, guardia di 3 s, rifiuto del server) | le chiamate funzionano durante aggiornamenti, riavvii e blocchi; storico come oggi | quelle chiamate non si controllano dall'API |
| b | rifiuto (congestione) | una sola strada, tutto controllabile | ogni aggiornamento del server fa fallire le chiamate in corso di inizio |
| c | attesa con musica finché il server torna | nessuna chiamata persa subito | chi chiama aspetta senza limite; peggio del rifiuto se il server non torna |

Scelta: **a**.

### 21.3 Dove sta la regola «solo il canale vero»

| | Cosa | Contro |
|---|---|---|
| A | il generatore sceglie sito per sito quali `Dial()` passano da Stasis | ogni sito nuovo va classificato; errori silenziosi (doppio bridge o nessuno) |
| **B** | ogni `Dial()` passa dalla subroutine, che sceglie con `CHANNEL(channeltype)` | un controllo a ogni chiamata (trascurabile) |

Scelta: **B**.

## 22. Scelte prese in autonomia

1. Ruling: il server collega le chiamate con una gamba `Local` che esegue lo stesso `Dial()`
   (approccio C) — opzioni, squilli, codici e rami del dialplan restano invariati per
   costruzione e il server tiene le due parti del bridge — costo: due canali `Local` per
   chiamata e regole nuove nel collettore; se un comportamento del §17 fallisce senza ripiego,
   il pezzo si ferma al Task 1.
2. Ruling: ogni `Dial()` passa dalla subroutine, e solo un canale non `Local` entra in Stasis
   — un bridge del server per chiamata, nessuna ricorsione, nessun sito da classificare a mano
   — costo: anche i `Dial()` di ring group, follow-me, filtro e parcheggio cambiano testo, e
   gli snapshot del generatore si riaccettano.
3. Ruling: code (`Queue()`) fuori da Stasis — riscrivere `app_queue` in ARI è il lavoro del
   contact center (Fase 7) — costo: le chiamate in coda non si mettono in attesa né si
   trasferiscono dall'API finché la Fase 7 non decide; dal telefono sì.
4. Ruling: ripiego con il `Dial()` classico in tutti i casi, mai un rifiuto — aggiornamenti con
   re-exec (ADR-0004) e riconnessioni di ARI non devono far fallire chiamate — costo: le
   chiamate servite dal ripiego non sono controllabili dall'API.
5. Ruling: guardia di 3 s con `TIMEOUT(absolute)` e l'estensione `T`, annullata dal server come
   prima azione — la prova del 2026-11-24 ha già mostrato scadenza, `T` e annullamento da ARI;
   3 s coprono un server lento senza far aspettare troppo — costo: con il server fermo ogni
   chiamata parte 3 s dopo; se V2 fallisce la guardia si toglie.
6. Ruling: bridge creato prima della risposta con chi chiama e la gamba dentro — squilli, 183,
   audio iniziale e CallerID della risposta passano come in un `Dial()` — costo: dipende da V1;
   con il ripiego di V1 l'audio prima della risposta dei trunk si perde.
7. Ruling: l'esito della gamba torna con `SHARED(YGG_SC_RESULT)` e il server lo copia in
   `DIALSTATUS` e `YGG_DIALCAUSE` — i rami dopo il `Dial()` leggono gli stessi valori, il server
   non deve capire gli esiti — costo: `${HANGUPCAUSE}` dopo il `Dial()` diventa
   `${YGG_DIALCAUSE}` in tre punti del generatore.
8. Ruling: la gamba trova chi chiama con l'`uniqueid` come exten e importa CallerID e
   un elenco fisso di variabili ereditate — nessuna dipendenza da come Asterisk copia le
   variabili alla creazione di un `Local` da ARI, e un test tiene l'elenco completo — costo: un
   `Set(__X=` nuovo nel generatore senza aggiornare l'elenco fa fallire un test (voluto).
9. Ruling: il server non legge né costruisce la stringa del `Dial()` — resta nel dialplan con i
   suoi `FILTER`; il server riceve solo lo slug — costo: il pezzo 5 che vorrà sapere chi
   squilla lo legge dagli eventi, non dalla stringa.
10. Ruling: esito illeggibile → `DIALSTATUS=CHANUNAVAIL` — il dialplan prende il ramo di «non
    raggiungibile» (voicemail o trunk successivo) invece di restare muto — costo: in un caso
    raro un occupato diventa «non raggiungibile».
11. Ruling: registro delle chiamate in `ServicesShared`, solo lettura — i pezzi 5 e 11 trovano
    bridge e canali senza toccare la macchina a stati; `AppState` si costruisce a mano in decine
    di test — costo: il registro sta accanto ai servizi di chiamata, come il bus del pezzo 3.
12. Ruling: nessun interruttore per spegnere Stasis — il ripiego copre i guasti del server e
    un interruttore sarebbe una seconda strada da provare per sempre — costo: un difetto della
    strada di Stasis che non porta al ripiego si corregge solo con una versione nuova.
13. Ruling: riconciliazione a ogni connessione, che chiude i bridge rimasti con una parte e
    completa i chiamanti in attesa di un esito — un server caduto a metà non lascia chiamate
    mute per sempre — costo: fra la caduta e la riconnessione una parte può restare in linea
    senza audio.
14. Ruling: nessuna vista, nessuna rotta v1, nessun tipo di evento nuovo — il pezzo cambia chi
    collega, non cosa si vede — costo: la prova che una chiamata passa dal server si legge con
    la CLI di Asterisk (f4d), non dall'API.
15. Ruling: prova su Asterisk reale come Task 1, con un ripiego deciso ora per ogni
    comportamento — è la sola parte del pezzo che non si prova con i test Rust, e la prova del
    2026-11-24 ha già coperto metà dei punti — costo: un task in più prima del codice e una
    pausa se V7 o V10 falliscono.
16. Ruling: interni 152, 153 e 154, porte 5111, 5112 e 5113, DID `0612000152` e chiamante `0699887755`
    nella f4d — liberi nell'intero script e accanto a quelli della f4c — costo nullo.
