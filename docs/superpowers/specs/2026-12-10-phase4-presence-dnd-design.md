# Presenza e non disturbare (Fase 4, pezzo 6) — spec

Data: 2026-12-10. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 6 — Presenza e non disturbare» e decisione 8 dell'utente («presenza e non disturbare:
tutto»). Si costruisce sugli eventi del pezzo 3 (spec
`docs/superpowers/specs/2026-12-10-phase4-events-design.md`, d'ora in poi «spec del pezzo 3»),
sulle chiamate in Stasis del pezzo 4 (ADR-0005) e sui comandi del pezzo 5 (ADR-0006, spec
`docs/superpowers/specs/2026-12-10-phase4-call-commands-design.md`, «spec del pezzo 5»). Parte da
`develop` dopo il merge del pezzo 5 e dopo i commit di questa spec e del suo piano; branch
`feat/phase4-presence-dnd`. Seed delle ACL **12**, una collezione nuova (`presence`), nessuna
migrazione degli utenti, **nessuna ADR nuova** (§21.4). Sezione di prova **f4f**.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
progettista, segnate **[scelta mia]** e raccolte in fondo nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

L'uscita della Fase 4 promette (punto 5): «un utente attiva il non disturbare dalla Web CTI (o
dal telefono, che resta allineato), le chiamate vanno alla destinazione di "nessuna risposta" del
suo interno, e il suo stato compare negli eventi». Un CRM vuole sapere se un collega è
raggiungibile prima di passargli un cliente; un centralinista vuole vedere chi è in riunione; la
Web CTI (pezzo 11) vuole un interruttore «non disturbare» che valga davvero, anche quando
l'utente lo preme sul telefono.

Oggi il centralino non ha un non disturbare: c'è quello locale dei telefoni, che rifiuta le
chiamate senza che il centralino lo sappia (la chiamata finisce come «occupato» o «non
disponibile» e nessun evento lo dice). Gli eventi del pezzo 3 hanno riservato `presence.*` e i
campi `dnd` e postazione di `extension.state` a questo pezzo.

Successo: l'interno 166 attiva il non disturbare con `*76` dal telefono; il tasto «Non
disturbare» del suo telefono si accende; un'applicazione con `Presence: Elenco` riceve
`presence.changed` con `dnd: true` e `source: phone`; una chiamata a 166 va alla sua casella senza
far squillare nulla e lo storico dice perché; l'applicazione con `Presence: Scrittura` spegne il
non disturbare con `PATCH /api/v1/presence/166` e il tasto si spegne; l'utente mette «in
riunione» dal pannello e tutti lo vedono, senza che cambi l'instradamento.

## 2. Obiettivi

1. **Non disturbare lato centralino, per interno**: con il non disturbare attivo nessun telefono,
   postazione o cellulare dell'interno squilla; la chiamata diretta va subito alla destinazione di
   «nessuna risposta» dell'interno (§6.2).
2. **Comandi dal telefono**: `*76` (inverte), `*78` (attiva), `*79` (disattiva), e `*76{n}` per
   il tasto del telefono, con un tono di conferma.
3. **Telefono allineato**: un tasto «Non disturbare» del provisioning, con la spia accesa quando
   il non disturbare del centralino è attivo (hint su uno stato `Custom:`), su tutti i produttori
   della Fase 3 che hanno tasti programmabili; il non disturbare locale dei telefoni spento dal
   provisioning dove il produttore lo permette, così ne esiste uno solo (§8).
4. **Stato manuale** dell'interno (e quindi dell'utente legato): `available`, `away`, `meeting`,
   `break`, `out_of_office`, solo informativo.
5. **Postazioni condivise**: il non disturbare segue l'utente seduto a una postazione (comandi e
   spia del telefono della postazione), e `extension.state` conta la postazione occupata (il caso
   rimandato dal pezzo 3).
6. **Eventi**: tipo nuovo `presence.changed`; `extension.state` con i campi nuovi `dnd` e `desk`;
   presenza nell'istantanea della connessione.
7. **API v1** `GET /api/v1/presence`, `GET /api/v1/presence/{extension}`,
   `PATCH /api/v1/presence/{extension}`, con il permesso nuovo `Presence`, OpenAPI, test
   d'inventario, audit.
8. **Pannello e TUI**: scheda «Presenza» nella pagina dell'interno, distintivo nell'elenco
   degli interni; le stesse azioni nella TUI.
9. **Storico**: passo `dnd` quando una chiamata trova l'interno in non disturbare.
10. **Prova end-to-end** `f4f` su debian-12 e alpine-3.22; le 16x, la f4c, la f4d e la f4e
    restano verdi.

## 3. Non obiettivi (questo pezzo)

- **Sincronizzazione nativa del non disturbare dei telefoni** (SIP «feature key
  synchronization», pacchetto `as-feature-event` di BroadWorks): Asterisk 22 non lo gestisce
  (§8.1). Backlog della Fase 11, se un giorno Asterisk lo offre.
- **Presenza sui tasti BLF degli interni** (PIDF con `CustomPresence`, stato `dnd` sulla spia
  dell'interno di un collega): la spia di un interno resta quella delle chiamate **[scelta
  mia]**; backlog.
- **Messaggio libero** accanto allo stato manuale («torno alle 15») e **scadenza** dello stato:
  backlog della Fase 11 **[scelta mia]** (un testo libero può contenere dati personali e va
  moderato).
- **Eccezioni al non disturbare** (lista di chi passa comunque, segretaria che supera il non
  disturbare, orari): backlog.
- **Stato manuale che cambia l'instradamento** (per esempio «fuori ufficio» che attiva il non
  disturbare): lo stato manuale resta solo informativo, come dice la scomposizione.
- **Web CTI** (pezzo 11) e **token personali** (pezzo 10): il servizio prevede l'ambito «solo il
  proprio interno» (`PresenceScope::Only`, §9.2) come il pezzo 5, ma nessuna rotta v1 lo usa.
- **Presenza degli utenti senza interno**: la presenza è dell'interno (§5.2); un utente senza
  interno non ne ha.
- **Webhook** (pezzo 9): `presence.changed` entra nel catalogo e il pezzo 9 lo consegnerà come
  gli altri tipi.

## 4. Anti-obiettivi

- Un telefono che dice «non disturbare» mentre il centralino fa squillare l'interno, o il
  contrario (due non disturbare che divergono: è il difetto noto dei centralini con il non
  disturbare locale e i codici di attivazione).
- Una chiamata a un interno in non disturbare che fa squillare un telefono, la postazione
  occupata o il cellulare «insieme».
- Un interno in non disturbare che non riceve più nemmeno le chiamate che ha avviato lui (il
  click-to-call del pezzo 5 fa squillare comunque il suo telefono).
- Un telefono di un altro interno che attiva o spegne il non disturbare di un collega con
  `*76{n}`.
- Un evento `presence.changed` che arriva a un altro tenant, o a chi non ha `Presence: Elenco`.
- Uno stato che resta diverso fra AstDB (che decide l'instradamento), MongoDB (la copia che
  leggono API e pannello) e la spia del telefono dopo un riavvio di Asterisk o del server.
- Un 200 della v1 quando il non disturbare non è stato scritto in Asterisk.

## 5. Stato attuale (dal codice)

### 5.1 Instradamento verso un interno

- `extension_exten` (`crates/yggdrasil-telephony/src/config_gen.rs`): l'exten dell'interno nel
  context interno `tenant-{slug}-sys_internal`. Passi, in ordine: controllo del **filtro
  segretaria** (`services::filter_check`, chiave AstDB `ygg/{slug}/filter/{n}` con la copia
  `active_copy`), controllo del **follow-me** (`apps::follow_me_check`, chiave
  `ygg/{slug}/followme/{n}`), contatti (`contacts_steps`), registrazioni, postazione occupata
  (`desk_steps`), `Dial` (un `Gosub` di `sys_dial` dal pezzo 4, `dial_step`) con il cellulare
  «insieme», poi i passi della casella (`vm::dial_status_steps`: `BUSY` → saluto «occupato»,
  `NOANSWER` → «non disponibile», `CHANUNAVAIL`/`CONGESTION` → «non disponibile», ognuno se
  attivo).
- Follow-me (`config_gen_apps.rs`, context `tenant-{slug}-fm_{n}`): telefoni dell'interno e
  passi in parallelo con le attese; alla fine il **passo finale** (ring group o coda) se c'è,
  altrimenti la casella «non disponibile» se `vm_on_no_answer` e la casella esiste, altrimenti
  `Hangup(${YGG_DIALCAUSE})` (`DIAL_HANGUP`).
- Ring group e passi del follow-me verso un interno usano `AppTargets::phone_steps` (telefoni e
  postazione, mai il follow-me). Il click-to-call del pezzo 5 usa la stessa funzione nel context
  `sys_c2cring`.
- Code: gli operatori squillano come `Local/{n}@tenant-{slug}-sys_agent/n`; `state_interface` è
  `hint:{n}@tenant-{slug}-sys_agent`; `ringinuse = no`.

### 5.2 Stati in AstDB e control context

- Il modello «AstDB fa fede, MongoDB tiene la copia» esiste già tre volte: follow-me
  (`ygg/{slug}/followme/{n}`, `1`/`0`, copia `follow_me.active_copy`, semina con l'operazione
  `seed`), filtro segretaria (`ygg/{slug}/filter/{n}`) e postazioni (`ygg/{slug}/hotdesk/{p}` e
  `ygg/{slug}/at/{n}`, specchio `Extension::occupant`).
- Il server scrive AstDB con i **control context** (`ygg-astdb`, `ygg-followme`, `ygg-queue`):
  un canale `Local/answer@ygg-…` creato via ARI esegue `run` con le variabili della richiesta e
  risponde con un `UserEvent` che porta `req` (`yggdrasil_ari::AstDbClient`).
- I codici dal telefono (`*21` follow-me, `*47` filtro, `*11`/`*12` postazioni) controllano chi
  chiama con `caller_steps`/`caller_identity` (`YGG_AGENT` dall'endpoint o da `YGG_CALLER`, che
  una postazione occupata imposta all'occupante) e rifiutano con `ss-noservice`.
- Le postazioni dal telefono mandano `UserEvent(YggHotDesk,…)`, letti da
  `services::hotdesk::run_hotdesk_events`; il riallineamento da AstDB gira a ogni connessione ad
  ARI e ogni 300 s (`reconcile_hotdesk`).
- Codici esatti del context interno: `SERVICE_CODES` = `*11 *12 *21 *45 *46 *47 *97 *98`, più i
  pattern `_*77X!` e `_*48X!` (`is_internal_number`). `*76`, `*78`, `*79` sono liberi.

### 5.3 Eventi (pezzo 3)

- Catalogo di otto tipi (`events/catalog.rs`): `call.*` (`ActiveCalls: Elenco`) ed
  `extension.state` (`Extensions: Elenco`); `presence.*` riservato e rifiutato dalla
  sottoscrizione.
- `ExtensionTracker` (`events/extensions.rs`): `registered`, `status` (`offline`, `idle`,
  `ringing`, `busy`), `ringing`, dagli endpoint PJSIP e dai canali attivi dell'endpoint
  `{slug}-{n}`; le postazioni sono escluse (spec del pezzo 3, §3 e ruling 4: «un utente seduto a
  una postazione appare libero sul suo interno finché non arriva il pezzo 6»).
- `ExtensionStateData` ha una vista sola (nessun numero esterno). Istantanea alla sottoscrizione
  (`EventBus::snapshot`).

### 5.4 Provisioning (Fase 3)

Produttori: Yealink, Snom, Fanvil, Grandstream, Poly (telefoni con tasti programmabili) e
Gigaset (basi DECT, `keys = 0`). Tasti: `KeyKind` salvato (`Line`, `Blf`, `Park`, `SpeedDial`,
`Service { code: ServiceCode }`, `Directory`), risolto in `KeyAction` (`Line`, `Blf { number }`,
`SpeedDial { number }`, `Directory`) che ogni generatore scrive nel suo formato. `ServiceCode`
oggi: `HotdeskLogin`, `HotdeskLogout`, `QueueToggle`, `QueuePause`, `Voicemail`. Nessun file
generato tocca oggi il non disturbare locale.

### 5.5 RBAC e v1

21 moduli (`Module::ALL`, ultimo `CallControl`), seed delle ACL all'11; `V1_ROUTES`,
`v1_permission`, `V1Caller`, `V1Tenant`, `V1Json` (422 sui campi sconosciuti), errore unico,
`ServiceError::Unavailable`.

## 6. Non disturbare: il modello

### 6.1 Dove sta lo stato

- **AstDB fa fede per l'instradamento**: `ygg/{slug}/dnd/{n}` = `1` (attivo) o `0` (spento);
  chiave assente = spento. Si scrive sempre e solo dal dialplan (codici del telefono e control
  context `ygg-dnd`), mai con `ygg-astdb` **[scelta mia]**: così chiave e spia si scrivono nello
  stesso passo e un solo evento racconta il cambio.
- **Spia del telefono**: lo stato di device `Custom:ygg-dnd-{slug}-{n}` = `INUSE` (attivo) o
  `NOT_INUSE`, scritto con `Set(DEVICE_STATE(…)=…)` subito dopo la chiave. Asterisk lo tiene in
  AstDB (`CustomDevstate/…`) anche dopo un riavvio (da provare, V2).
- **Copia in MongoDB**: documento `presence` dell'interno (§11.1), con `dnd` e il momento del
  cambio, per API, pannello, TUI ed eventi senza leggere Asterisk. Si riallinea dagli eventi
  `YggDnd` (§6.4) e dal riallineamento periodico (§6.5).
- A chiave assente e copia `dnd: true` (ripristino di un backup su un Asterisk nuovo) la
  riconciliazione **semina** la chiave dalla copia, come `seed` del follow-me; a chiave presente
  vince la chiave e la copia la segue.

### 6.2 Effetto sulle chiamate

Il controllo è un passo `GotoIf` su `"${DB(ygg/{slug}/dnd/{n})}"="1"` verso l'etichetta `dnd`
dello stesso exten. Dove sta:

| Strada | Dove | Effetto con il non disturbare attivo |
|---|---|---|
| Chiamata diretta all'interno (da un interno, da una rotta in entrata, da un IVR, da un trasferimento, da una consultazione del pezzo 5) | `extension_exten`, **dopo** il filtro segretaria e **prima** del follow-me | etichetta `dnd`: marcatore `UserEvent(YggStep,kind: dnd,extension: {n})`, poi la destinazione di «nessuna risposta» (sotto) |
| Membro di un ring group, passo «interno» di un follow-me di un altro interno | `phone_steps` (nella gamba `Local` del membro) | la gamba chiude con `Hangup(17)` senza squillare; gli altri membri squillano |
| Operatore di una coda | hint di `sys_agent` con `&Custom:ygg-dnd-{slug}-{n}` (lo stato combinato è `INUSE`: con `ringinuse = no` la coda lo salta) e, per difesa, lo stesso `GotoIf` nell'exten di `sys_agent` → `Hangup(17)` | l'operatore non squilla e resta nella coda (non va in pausa) |
| Segretaria di un filtro (gambe delle segretarie, `config_gen_services.rs`) | come i membri dei ring group | la segretaria in non disturbare non squilla; se sono tutte in non disturbare, la chiamata filtrata va all'uscita «nessuna risposta» del filtro |
| Ritorno dal parcheggio a chi ha parcheggiato | nessun controllo | il telefono di chi ha parcheggiato squilla comunque (la chiamata l'ha messa lui) |
| Gamba dei telefoni nel follow-me dell'interno stesso | nessun controllo | non serve: il controllo nell'exten viene prima del follow-me |
| Click-to-call del pezzo 5 (`sys_c2cring`) | nessun controllo | il telefono di chi avvia la chiamata squilla comunque |
| Paging (`page_group`) e intercom | nessun controllo **[scelta mia]** | gli annunci arrivano anche in non disturbare |
| Risposta per assente, parcheggio, conferenze, chiamate in uscita dell'interno | nessun controllo | invariati |

**Destinazione di «nessuna risposta»** (etichetta `dnd`), decisa alla generazione:
1. se l'interno ha un follow-me utilizzabile con un **passo finale** (ring group o coda) e il
   follow-me è attivo (stessa espressione di `follow_me_check`): il passo finale, senza i passi
   intermedi né i telefoni **[scelta mia]**;
2. altrimenti, se la casella esiste e `vm_on_no_answer` è attivo: la casella con il saluto «non
   disponibile» (`vm::box_goto(…, Greeting::Unavailable)`);
3. altrimenti **occupato**: `Hangup(17)` (il chiamante sente occupato, il trunk riceve 486).

Nota del 2026-12-10 (builder check): `phone_steps` ha più chiamanti. Il controllo non va dentro
`phone_steps` per tutti: il generatore ha una variante con il controllo, usata **solo** dai
membri dei ring group, dai passi «interno» del follow-me di un altro interno e dalle gambe delle
segretarie; il ritorno dal parcheggio, la gamba dei telefoni del follow-me dell'interno stesso e
`sys_c2cring` restano senza **[scelta mia]**.

Nota del 2026-12-10 (builder check), code: per la coda un operatore in non disturbare vale come
un operatore **occupato** (l'hint combinato è `INUSE`). `joinempty` e `leavewhenempty` restano
`paused,unavailable,invalid`: se tutti gli operatori sono in non disturbare, chi entra aspetta
come quando sono tutti occupati, fino all'uscita a tempo della coda (`max_wait_s`) se c'è, e non
prende l'uscita «nessun operatore» **[scelta mia]**. Scritto nel README; chi vuole uscire dalla
coda usa `*45`.

Nota del 2026-12-10 (Task 2, fix round 1), device delle code: l'hint di `sys_agent` **non** usa
la spia `Custom:ygg-dnd-{slug}-{n}`. Spenta, la spia vale `NOT_INUSE`, e nell'unione degli stati
dell'hint `NOT_INUSE` batte `UNAVAILABLE`: dopo il primo spegnimento (o un `clear`) un operatore
con il telefono non registrato varrebbe `Idle` e `joinempty`/`leavewhenempty` con `unavailable`
non scatterebbero più. L'hint unisce invece un device a parte, solo per le code,
`Custom:ygg-dndq-{slug}-{n}`: `INUSE` con il non disturbare acceso, `UNAVAILABLE` spento (come
`Custom:yggat-…` delle postazioni). Lo scrivono `sys_dndset` (accanto alla spia) e `clear` di
`ygg-dnd` (`UNAVAILABLE`); mai scritto vale `UNKNOWN`, che non cambia l'unione. Le postazioni non
hanno non disturbare né device delle code: i passi di `sys_hotdesk` e `desk` di `ygg-dnd`
scrivono solo la spia `*76{p}`. Provato su Asterisk 22.11 (resoconto, «Fix round 1»): telefono
non registrato e non disturbare spento dopo `*76` acceso e spento → la coda rifiuta subito
(`JOINEMPTY`); registrato e spento → squilla; registrato e acceso → non provato (V5).

Nota del 2026-12-10 (Task 2, fix round 1), limite: una **postazione** membro di un ring group
squilla anche se il suo occupante è in non disturbare. Il controllo sta nella gamba del membro
e usa il numero del membro (la postazione, che non ha non disturbare), non quello
dell'occupante; chi occupa la postazione è protetto solo sulle chiamate al proprio interno
**[scelta mia]**. Da scrivere nel README (Task 12).

Il filtro segretaria resta prima: la chiamata filtrata va alla segretaria come oggi; quando la
segretaria la passa con `*48{n}`, la chiamata arriva all'exten dell'interno senza filtro e
incontra il non disturbare **[scelta mia]**.

Una **postazione** non ha non disturbare: il suo exten non cambia. Chi la occupa è protetto dal
controllo sul proprio exten, che viene prima di `desk_steps` (la postazione non squilla).

### 6.3 Comandi dal telefono

Nel context interno, solo se il tenant ha almeno un interno che non è una postazione:

| Codice | Chi | Effetto |
|---|---|---|
| `*76` | l'interno che chiama (o l'occupante, da una postazione occupata) | inverte |
| `*78` | come sopra | attiva |
| `*79` | come sopra | disattiva |
| `*76{n}` | solo l'interno `n` (o chi occupa una postazione dal cui telefono chiama `n` stesso, cioè `YGG_AGENT` = `n`) | inverte; è anche l'exten dell'hint della spia |

- Chi chiama si riconosce con `caller_steps` (`YGG_AGENT`); `YGG_AGENT` deve avere un exten in
  `tenant-{slug}-sys_dnd` (un exten per interno che non è una postazione e ha un numero
  identificatore), altrimenti il rifiuto di oggi (`ss-noservice`). Per `*76{n}`, in più,
  `YGG_AGENT` deve essere `n`.
- Tutti i codici fanno `Goto(tenant-{slug}-sys_dnd,${YGG_AGENT},1)` con `YGG_DND_OP` = `toggle`,
  `on` o `off`. L'exten di `sys_dnd` per l'interno `n`:
  ```
  exten => {n},1,Answer()
   same => n,Set(CHANNEL(language)={lingua})
   same => n,Set(YGG_DND=${IF($["${YGG_DND_OP}"="on"]?1:${IF($["${YGG_DND_OP}"="off"]?0:${IF($["${DB(ygg/{slug}/dnd/{n})}"="1"]?0:1)})})})
   same => n,Gosub(tenant-{slug}-sys_dndset,{n},1(${YGG_DND},phone,))
   same => n,Playback(do-not-disturb&${IF($[${YGG_DND}=1]?activated:de-activated)})
   same => n,Hangup(16)
  ```
- Subroutine `tenant-{slug}-sys_dndset`, un exten per interno (argomenti: valore `0`/`1`,
  origine, `req`):
  ```
  exten => {n},1,Set(YGG_PREV=${IF($["${DB(ygg/{slug}/dnd/{n})}"="1"]?1:0)})
   same => n,Set(DB(ygg/{slug}/dnd/{n})=${ARG1})
   same => n,Set(DEVICE_STATE(Custom:ygg-dnd-{slug}-{n})=${IF($[${ARG1}=1]?INUSE:NOT_INUSE)})
   same => n,Set(YGG_AT=${FILTER(0-9a-zA-Z_,${DB(ygg/{slug}/at/{n})})})
   same => n,GotoIf($["${YGG_AT}"=""]?done)
   same => n,GotoIf($["${FILTER(0-9a-zA-Z_,${DB(ygg/{slug}/hotdesk/${YGG_AT})})}"!="{n}"]?done)
   same => n,Set(DEVICE_STATE(Custom:ygg-dnd-{slug}-${YGG_AT})=${IF($[${ARG1}=1]?INUSE:NOT_INUSE)})
   same => n(done),UserEvent(YggDnd,slug: {slug},extension: {n},dnd: ${ARG1},prev: ${YGG_PREV},source: ${ARG2},req: ${ARG3})
   same => n,Return()
  ```
  (la postazione occupata copia la spia del suo occupante, §7).
- Suoni: `do-not-disturb` seguito da `activated`/`de-activated` (suoni di base di Asterisk;
  `activated`/`de-activated` li usa già il follow-me). Se `do-not-disturb` manca nei pacchetti
  di suoni installati (V8), solo `activated`/`de-activated`.
- `*76`, `*78`, `*79` entrano in `SERVICE_CODES`; `*76{n}` sono exten esatti per interno: un
  numero esterno uguale a `*76{n}` non diventa mai una rotta in uscita (`is_internal_number`
  li conosce, come `*48X!`), e la validazione degli interni e dei codici rifiuta un interno che
  comincia con `*76`, `*78` o `*79` (oggi gli interni sono identificatori: non possono
  cominciare con `*`; il controllo è un test).
- Hint: per ogni interno con il suo exten in `sys_dnd`,
  `exten => *76{n},hint,Custom:ygg-dnd-{slug}-{n}` nel context interno (quello che i telefoni
  usano come `subscribe_context`).

Nota del 2026-12-10 (Task 2, fix round 1): un trasferimento cieco verso `*76`, `*78` o `*79` (dal
telefono o con il comando del pezzo 5) cambia il non disturbare di **chi trasferisce**, non del
trasferito: il context del trasferimento imposta `YGG_CALLER` all'interno che trasferisce, e
`YGG_AGENT` viene da lì. È lo stesso comportamento di `*21` e degli altri codici di servizio
**[scelta mia]**.

### 6.4 Control context `ygg-dnd` (dal server)

Come `ygg-followme`: canale `Local/answer@ygg-dnd` creato via ARI con le variabili
`YGG_REQ`, `YGG_SLUG`, `YGG_EXT`, `YGG_OP` (`on`, `off`, `seed`, `desk`, `clear`), `YGG_SRC`
(`api`, `panel`, `tui`, `sync`), filtrate come in `ygg-followme`:
- `on`/`off`: `GotoIf` sull'esistenza di `tenant-{slug}-sys_dndset,{ext},1`, poi
  `Gosub(tenant-${YGG_S}-sys_dndset,${YGG_X},1(1|0,${YGG_SRC},${YGG_R}))`. La risposta è lo
  stesso `UserEvent(YggDnd,…)` con `req` pieno.
- `light` (solo se V2 applica il suo ripiego): riscrive la spia dell'interno dalla chiave,
  senza toccare la chiave e senza `YggDnd`; risposta `YggDndDesk`.
- `seed`: come `on` solo se la chiave manca (`DB_EXISTS`), altrimenti un `YggDnd` con lo stato
  che resta, `source: sync`.
- `desk` (`YGG_EXT` = una postazione): ricopia sulla spia della postazione lo stato del suo
  occupante, `NOT_INUSE` se libera; risposta `UserEvent(YggDndDesk,req: …,status: ok)`. Lo
  chiamano il servizio delle postazioni dopo un accesso o un'uscita dal pannello e la
  riconciliazione (§7).
- `clear`: cancella la chiave e mette la spia a `NOT_INUSE`, senza controllare che l'interno
  esista (un interno cancellato deve potersi pulire); risposta `YggDndDesk`-like con
  `status: ok`. La chiamano la cancellazione di un interno e la riconciliazione per le chiavi
  orfane.
- Errori: `UserEvent(YggDnd,req: …,status: error)`; il client ARI risponde
  `AstDbError::Failed` come per il follow-me.

Nota del 2026-12-10 (Task 1, V3): provato su Asterisk 22.11.
- La risposta arriva dal `;1` di `Local/answer@ygg-dnd-XXXXXXXX`, sul WebSocket dell'app degli
  eventi.
- Gli errori sono sempre `YggDnd` `status: error`, anche per `desk` (con un numero che non è
  una postazione) e per `clear`. Quindi il client accetta `YggDnd` e `YggDndDesk` per ogni
  operazione.
- `light` non esiste: V2 è riuscita.
- `YGG_SRC` si filtra con `FILTER(a-z,…)`.
- Un `YggDnd` partito dal telefono ha `req` presente ma vuoto.

### 6.5 Riallineamento

A ogni connessione ad ARI (con i tentativi di `reconcile_hotdesk`) e ogni 300 s, per tenant:
1. legge la famiglia `ygg/{slug}/dnd` (con `ygg-astdb`, sola lettura);
2. per ogni interno con il suo exten in `sys_dnd`: chiave presente → la copia la segue (con
   `presence.changed` `source: sync` se cambia); chiave assente e copia `dnd: true` → `seed`;
3. chiavi di interni che non esistono più (o che sono diventati postazioni) → `clear`, solo se
   orfane in due giri consecutivi (regola delle postazioni);
4. per ogni postazione: `desk` (la spia segue l'occupante anche dopo un riavvio di Asterisk o un
   accesso fatto mentre il server era fermo).

Ogni cambio della copia passa dalla stessa funzione che pubblica gli eventi (§10).

## 7. Postazioni condivise

- Il non disturbare è **dell'interno dell'utente**, non della postazione **[scelta mia]**: chi
  occupa una postazione porta con sé il suo stato; la postazione non ne ha uno.
- **Comandi**: dal telefono di una postazione occupata `*76`, `*78`, `*79` agiscono
  sull'occupante (`YGG_AGENT` viene da `YGG_CALLER`); da una postazione libera si rifiutano.
- **Spia**: il tasto «Non disturbare» di un telefono di postazione è un BLF su `*76{p}` (il
  numero della postazione), con l'hint `exten => *76{p},hint,Custom:ygg-dnd-{slug}-{p}`. Lo
  stato di quel device è la copia di quello dell'occupante, scritta:
  - da `sys_dndset` quando l'occupante cambia il suo non disturbare (§6.3);
  - da `sys_hotdesk` all'accesso (`*11`: copia lo stato dell'occupante) e all'uscita (`*12`:
    `NOT_INUSE`), con due passi in più nel context di oggi;
  - dal servizio delle postazioni dopo un accesso o un'uscita dal pannello (`desk` di
    `ygg-dnd`), e dalla riconciliazione.
- Premere il tasto di una postazione compone `*76{p}`: l'exten di `*76{p}` per una postazione
  fa `Goto` a `sys_dnd` dell'occupante con `toggle` (rifiuto se libera), quindi la regola
  «`YGG_AGENT` = `n`» del §6.3 vale per gli interni, quella «occupante» per le postazioni.
- **Stato degli interni** (`extension.state`, il caso rimandato dal pezzo 3): finché `U` occupa
  la postazione `P` (fonte: lo specchio `Extension::occupant`, aggiornato da
  `run_hotdesk_events` e dalla riconciliazione delle postazioni, che il tracciatore ascolta), lo
  stato di `U` conta anche l'endpoint `{slug}-{P}`:
  - `registered` = endpoint di `U` online **oppure** endpoint di `P` online;
  - attività = canali dell'endpoint di `U` più quelli dell'endpoint di `P`, con la regola del
    pezzo 3;
  - campo nuovo `desk` = `P`, `null` senza postazione.
  Una postazione resta fuori da `extension.state` come oggi.

  Nota del 2026-12-10 (Task 8, fix 1), da dove il tracciatore sa chi occupa una postazione:
  - gli `UserEvent(YggHotDesk,…)` del telefono li applica subito;
  - le operazioni del pannello (accesso, uscita, cancellazione o cambio di ruolo di un interno)
    lo avvisano dal bus dopo il riallineamento dello specchio, anche dopo un errore a metà;
  - il riallineamento periodico delle postazioni (`reconcile_hotdesk`) non ha il bus: le sue
    correzioni arrivano con la rilettura dell'elenco degli interni, entro 60 s.

## 8. Telefoni: allineamento per produttore

### 8.1 Perché non la sincronizzazione nativa

I telefoni con la «feature key synchronization» (Yealink, Poly, Grandstream, Snom, Fanvil, e
anche Cisco) usano il pacchetto SIP `as-feature-event` di BroadWorks: il telefono manda un
SUBSCRIBE e il centralino risponde con NOTIFY che contengono `DoNotDisturbEvent`; il telefono
cambia lo stato con un SUBSCRIBE che porta `SetDoNotDisturb`. **Asterisk 22 non registra un
gestore per `as-feature-event`**: risponde 489 Bad Event (la proposta
`res_pjsip_device_features` non è mai entrata in Asterisk, e quella discussa sulla lista degli
sviluppatori passava dall'AMI, spento per scelta). Il server non parla SIP e non vede i
SUBSCRIBE. Farlo vorrebbe dire un modulo C di Asterisk o un proxy SIP davanti ad Asterisk: un
vincolo nuovo che richiederebbe un'ADR, e che questo pezzo **non** prende (§21.1). V1 lo
conferma su Asterisk 22.11.

L'alternativa classica, i codici di attivazione mandati dal tasto DND del telefono (per esempio
`account.X.dnd.on_code` di Yealink), allinea solo nel verso telefono → centralino, e il non
disturbare locale del telefono resta acceso anche quando lo spegne la Web CTI: è l'anti-obiettivo
dei due stati che divergono.

### 8.2 La scelta: un solo non disturbare, con una spia

- Il non disturbare è **solo quello del centralino**.
- Il provisioning **spegne il non disturbare locale** del telefono, dove il produttore lo
  permette con un parametro documentato, così il tasto DND del telefono non può rifiutare le
  chiamate di nascosto.
- Un **tasto programmabile nuovo** «Non disturbare» (`ServiceCode::Dnd`) diventa un BLF su
  `*76{n}` (`n` = il numero della linea 1 del telefono: un interno o una postazione): la spia è
  accesa quando il non disturbare è attivo, e premerlo lo inverte. È il modello dei centralini
  Asterisk con il tasto «DND» come BLF su uno stato `Custom:`.
- Chi non ha tasti (o non configura il tasto) usa i codici `*76`, `*78`, `*79`.

### 8.3 Per produttore

| Produttore | Non disturbare locale spento (parametro da confermare nel Task 1 sulla guida dell'amministratore del produttore) | Tasto «Non disturbare» | Esito |
|---|---|---|---|
| Yealink | `features.dnd.allow = 0` | BLF (tipo 16) su `*76{n}` | allineato |
| Poly | `feature.doNotDisturb.enable = 0` | BLF (`attendant.resourceList`) su `*76{n}` | allineato |
| Snom | impostazione «Block DND» (nome del parametro da confermare) | `blf sip:*76{n}@…` | allineato |
| Grandstream | parametro P del non disturbare locale (da confermare) | BLF (VPK/MPK) su `*76{n}` | allineato |
| Fanvil | parametro del non disturbare locale (da confermare) | BLF `*76{n}@1/bc` | allineato |
| Gigaset (DECT) | nessun parametro: il non disturbare dei portatili è locale | nessun tasto (`keys = 0`) | **fuori**: solo i codici `*76`/`*78`/`*79`, senza spia; il non disturbare locale del portatile resta e non è allineato (scritto nel README) |

Ripiego deciso ora: un produttore il cui parametro non si trova nella guida ufficiale (Task 1)
**non** riceve la riga del non disturbare locale; riceve il tasto e i codici, e il README lo
elenca fra gli «allineati solo con il tasto» (il tasto DND del telefono, se premuto, rifiuta in
locale senza che il centralino lo sappia). Nessun parametro inventato nei file.

- La riga del non disturbare locale è scritta sempre (non è un'impostazione) **[scelta mia]**:
  un amministratore che la vuole diversa usa le righe aggiuntive dei template della Fase 3, che
  vengono dopo.
- La «feature key synchronization» resta spenta (valore predefinito dei produttori): nessun file
  generato la accende, e un test lo verifica per Yealink (`account.X.feature_key_sync` assente
  o `0`) e Poly (`voIpProt.SIP.serverFeatureControl.dnd` assente o `0`).
- Il tasto si risolve in `KeyAction::Blf { number: "*76{n}" }`: i generatori non cambiano. Senza
  un interno o una postazione sulla linea 1 il tasto è orfano (`KeyWarning::Orphan`, «nessun
  interno sulla linea 1»). Etichetta predefinita «Non disturbare» (al più 20 caratteri: entra).

Nota del 2026-12-10 (Task 1, verifica sulle fonti ufficiali; fonti e versioni nel resoconto
`docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`):
- **Yealink**: confermato `features.dnd.allow = 0`. La sincronizzazione si chiama
  `features.feature_key_sync.enable` (globale) e `account.X.feature_key_sync.enable`, con
  predefinito `0`; il test la cerca con questi nomi.
- **Poly**: confermato `feature.doNotDisturb.enable = 0`, in UC Software 6.4.0 e in PVOS 8.2.1
  (il telefono si riavvia). `voIpProt.SIP.serverFeatureControl.dnd` ha predefinito `0`.
- **Snom**: il parametro è `no_dnd` = `on` («Block DND»).
- **Grandstream**: il parametro è `P8446 = 0` («Enable DND Feature»), nei modelli di
  configurazione GRP261x 1.0.13.127, GRP26xx 1.0.15.23 e GXP21xx 1.0.11.106.
- **Fanvil**: **non confermato**. Si applica il ripiego qui sopra: nessuna riga, solo il tasto e
  i codici, e nel README Fanvil sta fra gli «allineati solo con il tasto».

## 9. API v1

### 9.1 Permesso

Modulo RBAC nuovo **`Presence`** («Presenza», descrizione «Non disturbare e stato manuale degli
interni.»): `Elenco` vede l'elenco e riceve `presence.changed`, `Lettura` il dettaglio,
`Scrittura` cambia non disturbare e stato. Seed 12: `Scrittura` a `tenant-admin`, `Nessuno` a
`privacy-admin` **[scelta mia]** (come `CallControl` nel seed 11). `Module::ALL` passa a 22
(ultimo `Presence`). Si concede alle applicazioni.

### 9.2 Ambito

Nel servizio `services::presence`, `PresenceScope`:
- `All`: applicazione o sessione con `Presence: Scrittura` (o `Elenco`/`Lettura` per le letture);
- `Only(n)`: per i pezzi 10 e 11, solo nel servizio e nei suoi test: legge e scrive solo
  l'interno `n` (un altro interno dà 404, perché la sua esistenza non trapeli); l'elenco ha solo
  `n`.

La v1 usa sempre `All`.

### 9.3 Rotte

| Metodo e percorso | Permesso | Corpo | Risposta |
|---|---|---|---|
| `GET /api/v1/presence` | Presence: Elenco | query `limit`, `cursor`, `dnd` (`true`/`false`), `status` | 200 pagina di `Presence` |
| `GET /api/v1/presence/{extension}` | Presence: Lettura | — | 200 `Presence` |
| `PATCH /api/v1/presence/{extension}` | Presence: Scrittura | `{"dnd"?: bool, "status"?: "…"}` | 200 `Presence` |

- `{extension}`: numero di un interno del tenant che non è una postazione; altrimenti 404.
- `PATCH`: `deny_unknown_fields`; almeno un campo (422 `validation` senza `field` se vuoto); i
  due campi insieme si applicano prima `dnd` (che può fallire con 503), poi `status`: un 503
  lascia tutto com'era.
- `dnd` uguale a quello attuale: la richiesta va **sempre** ad Asterisk (`on`/`off` di
  `ygg-dnd`), perché la copia in MongoDB può essere indietro fino al prossimo riallineamento.
  La risposta `YggDnd` porta `prev` (il valore della chiave prima della scrittura): con `prev`
  uguale al valore scritto non c'è audit; la copia si riallinea comunque, e
  `presence.changed` esce solo se la copia cambia (con `source: sync` se era la copia a essere
  indietro, con l'origine della richiesta se è cambiata la chiave). Un `PATCH` con il solo
  `dnd` chiede quindi sempre ARI (503 senza) **[scelta mia]** (nota del 2026-12-10, builder
  check: la prima stesura confrontava con la copia e poteva rispondere 200 con la chiave
  diversa).
- Ogni rotta ha la sua `PermissionDeclaration`, il suo `#[utoipa::path]` e i test 200/401/403.

### 9.4 Risorsa `Presence`

```json
{
  "extension": "166",
  "name": "Mario Rossi",
  "dnd": true,
  "dnd_changed_at": "2026-12-10T09:15:02Z",
  "status": "meeting",
  "status_changed_at": "2026-12-10T09:00:00Z",
  "state": {"registered": true, "status": "idle", "ringing": false, "desk": null}
}
```

- `dnd`: la copia in MongoDB (§6.1); `dnd_changed_at` `null` se mai cambiato.
- `status`: `available` (predefinito), `away`, `meeting`, `break`, `out_of_office`;
  `status_changed_at` `null` se mai cambiato.
- `state`: lo stato derivato dal centralino come in `extension.state` (gli stessi campi, senza
  `extension`, `name`, `dnd`), `null` se il tracciatore degli eventi non è disponibile (ARI
  scollegato all'avvio).
- L'elenco è a cursore sul numero dell'interno, solo interni del tenant che non sono
  postazioni, anche senza documento `presence` (valori predefiniti).

### 9.5 Errori

| Stato | `code` | Quando |
|---|---|---|
| 400 | `validation` | corpo non JSON |
| 401 | come la v1 | credenziale assente o non valida |
| 403 | `forbidden` | manca `Presence` al livello della rotta |
| 404 | `not_found` | interno inesistente nel tenant, postazione, o fuori da `Only` |
| 422 | `validation` | campo sconosciuto, `status` sconosciuto, `dnd` non booleano, corpo vuoto, filtro `dnd`/`status` non valido (`field` indica quale) |
| 429 | come la v1 | limite di frequenza |
| 503 | `presence_unavailable` | il cambio di `dnd` chiede Asterisk e il control context non risponde entro 5 s, o ARI non è connesso |

Nota del 2026-12-10 (Task 7, fix round 1), 503 per timeout: il dialplan può aver scritto
la chiave anche se la risposta è arrivata oltre il tempo massimo. In quel caso la copia segue
dall'evento `YggDnd` (o dal riallineamento), senza audit: la richiesta ha già risposto 503.

Nota del 2026-12-10 (review finale), i 5 s valgono senza contesa: le richieste dello stesso
tenant passano una alla volta dal lucchetto del tenant (§11.3). Con N richieste sullo stesso
tenant e Asterisk lento, una richiesta può attendere il lucchetto prima dei suoi 5 s, quindi
più di 5 s in tutto.

### 9.6 Audit

`presence.dnd` (dettagli: `extension`, `dnd`) e `presence.status` (`extension`, `status`), con
l'attore (utente o `applicazione:<id>`), solo per i cambi veri dalla v1, dal pannello e dalla
TUI. I cambi dal telefono non vanno nell'audit **[scelta mia]** (come `*21` e `*47` oggi): li
raccontano gli eventi con `source: phone`.

## 10. Eventi

### 10.1 `presence.changed` (tipo nuovo)

Catalogo: `presence.changed`, modulo `Presence`, livello `Elenco`, descrizione «Cambia il non
disturbare o lo stato manuale di un interno.». `CATALOG` passa a nove tipi; `presence.*` si
sottoscrive come gli altri gruppi.

`data`:

| Campo | Regole |
|---|---|
| `extension` | numero dell'interno |
| `name` | nome visualizzato |
| `dnd` | stato attuale |
| `status` | stato manuale attuale |
| `changed` | `["dnd"]`, `["status"]` o tutti e due |
| `source` | `phone`, `api`, `panel`, `tui`, `sync` (riallineamento) |

Una vista sola (nessun numero esterno). Esce quando cambia la copia in MongoDB, mai due volte
per lo stesso cambio (un `YggDnd` con `req` di una richiesta già applicata non ripubblica).

Nota del 2026-12-10 (Task 7, fix round 1): un `PATCH` con `dnd` e `status` produce due
eventi separati, prima `changed: ["dnd"]` e poi `changed: ["status"]`, ognuno solo se cambia.
Il servizio non emette mai `changed: ["dnd","status"]`.

Nota del 2026-12-10 (review finale), origine `sync`: se il riallineamento legge la chiave prima
che arrivi un evento `YggDnd` ancora in coda, scrive la copia per primo e l'evento non trova più
nulla da cambiare. Il cambio esce allora con `source: sync` anche se veniva dal telefono o
dalla v1.

### 10.2 `extension.state` (campi nuovi)

Aggiunte compatibili a `ExtensionStateData`: `dnd: bool` e `desk: string | null` (§7). Un
evento esce anche quando cambia uno dei due. `status` e `ringing` mantengono il significato del
pezzo 3 (il non disturbare **non** cambia `status`: un interno in non disturbare e libero è
`idle` con `dnd: true`) **[scelta mia]**.

Nota del 2026-12-10 (builder check), visibilità: `dnd` e `desk` in `extension.state` si vedono
con `Extensions: Elenco`, come la registrazione e l'attività; lo `state` dentro la risorsa
`Presence` si vede con `Presence: Lettura`. È voluto **[scelta mia]**: il non disturbare cambia
l'instradamento dell'interno come lo cambia un telefono occupato, e nessuno dei due dati è un
dato personale (è già visibile ai colleghi con un BLF). Lo **stato manuale** e l'origine dei
cambi restano solo in `presence.changed`, nell'istantanea della presenza e nella risorsa v1, con
il permesso `Presence`. Il modello a una vista del pezzo 3 non cambia.

### 10.3 Istantanea

L'istantanea della sottoscrizione (`EventBus::snapshot`) porta anche la presenza di tutti gli
interni del tenant quando la connessione è sottoscritta a `presence.changed`: un elenco con la
forma di `data` senza `changed` e `source`. Una connessione senza `Presence: Elenco` non la
riceve.

### 10.4 Da dove vengono

- `UserEvent(YggDnd,…)` di `sys_dndset` e di `ygg-dnd` (sul WebSocket `subscribeAll` dell'app
  degli eventi, come `YggHotDesk`), letti da un task sequenziale `run_presence_events` accanto a
  `run_hotdesk_events`: valori validati (`slug` di un tenant noto, `extension` identificatore,
  `dnd` `0`/`1`, `source` fra i cinque), copia in MongoDB, poi `presence.changed` ed
  `extension.state`.
- Lo stato manuale lo scrive solo il servizio (MongoDB), che pubblica subito.
- Il tracciatore di `extension.state` legge la copia `dnd` all'avvio e la aggiorna dagli stessi
  cambi.

## 11. Server

### 11.1 Modello dati

Collezione **`presence`** nel database del tenant, `_id` = numero dell'interno:

```
{ "_id": "166", "dnd": true, "dnd_changed_at": ISODate, "dnd_source": "phone",
  "status": "meeting", "status_changed_at": ISODate }
```

- Documento assente = `dnd: false`, `status: available`.
- Cancellare un interno cancella il suo documento e chiama `clear` di `ygg-dnd`; cambiare il
  numero di un interno (se il pannello lo permette) vale come cancellazione e creazione.
- Un interno che diventa postazione perde il documento.
- Catalogo del backup: `presence` classificata come **stato** (si salva e si ripristina; dopo un
  ripristino la riconciliazione semina AstDB dalla copia, §6.1).
- Indici: solo `_id`.

### 11.2 Moduli

- `yggdrasil-telephony`: `config_gen` (controlli del §6.2, `sys_dnd`, `sys_dndset`, codici,
  hint, passi in `sys_hotdesk`, hint di `sys_agent`, `ygg-dnd`); `presence.rs` (dominio:
  `PresenceStatus`, documento, lettura e scrittura in MongoDB, `PRESENCE_COLLECTION`);
  `provisioning/keys.rs` (`ServiceCode::Dnd`, risoluzione) e i generatori (riga del non
  disturbare locale); `cdr` (passo `dnd`).
- `yggdrasil-ari`: `AstDbClient::dnd(slug, ext, op, source)` sul modello di `follow_me_op`, con
  la risposta `YggDnd`/`YggDndDesk`.
- `yggdrasil-acl`: `Module::Presence`, seed 12.
- `yggdrasil-server`: `services::presence` (letture, `set_dnd`, `set_status`, ambito, audit,
  riallineamento, `run_presence_events`), `events` (catalogo, tracciatore, istantanea),
  `api_v1/presence.rs`, server function del pannello, canale della TUI, servizio delle
  postazioni (`desk` dopo accesso e uscita), cancellazione degli interni (`clear`).
- `yggdrasil-ui` e `yggdrasil-tui`: §13.

### 11.3 Concorrenza

- Le scritture del non disturbare di uno stesso tenant passano da un lucchetto del servizio
  (come `HotDesk`), così una richiesta v1 e una del pannello non si intrecciano; i codici dal
  telefono non passano dal lucchetto (le serializza Asterisk sulla chiave) e la copia segue
  l'ordine degli eventi `YggDnd`.
- La v1 risponde dopo il `YggDnd` con il suo `req` (il valore scritto) e dopo l'aggiornamento
  della copia: una `GET` subito dopo vede il valore nuovo.

Nota del 2026-12-10 (review finale): se il task degli eventi resta indietro più di 1 s, la
richiesta non aspetta oltre e il ripiego scrive la copia da sé con il valore della risposta.
Gli eventi del telefono arrivati prima e ancora in coda si applicano dopo e possono riportare
la copia a un valore vecchio: la copia può restare indietro rispetto ad AstDB fino al
riallineamento.

## 12. Storico

- Marcatore `UserEvent(YggStep,kind: dnd,extension: {n})` all'etichetta `dnd` dell'exten
  dell'interno (§6.2). Il collettore apre un passo **`dnd`** (subject `n`, esito `Success`), poi
  segue la destinazione come per un follow-me che non risponde (casella, ring group, coda) o
  chiude con esito `busy`.
- Registro chiamate del pannello e della TUI: «L'interno {n} era in non disturbare», icona del
  passo, colonne `Non disturbare` / `interno {n}`.
- Eventi delle chiamate: nessun tipo nuovo; il passo compare nel percorso della chiamata come gli
  altri passi.
- Nessun marcatore per i membri dei ring group e gli operatori delle code in non disturbare (non
  squillano: nessun passo `ring` per loro) **[scelta mia]**.

## 13. Pannello e TUI

- **Pannello** (solo componenti e blocchi rust-ui, testi nel crate condiviso):
  - pagina dell'interno: scheda «Presenza» (sotto il follow-me) con interruttore «Non
    disturbare», scelta dello stato manuale, momento e origine dell'ultimo cambio («dal
    telefono», «dall'API», «dal pannello», «dalla TUI», «riallineamento»), e la spiegazione dei
    codici (`*76`, `*78`, `*79`) e del tasto; in sola lettura con `Presence: Lettura`, nascosta
    senza; scrittura con `Presence: Scrittura`; con Asterisk non raggiungibile il messaggio di
    errore delle postazioni;
  - elenco degli interni: distintivo «Non disturbare» accanto all'interno (con
    `Presence: Elenco`);
  - tasti programmabili del telefono: tipo nuovo «Non disturbare» fra i codici di servizio.
- **TUI**: nella schermata degli interni, nel dettaglio, righe «Non disturbare» e «Stato»; tasto
  `d` inverte il non disturbare, tasto `p` sceglie lo stato manuale (con `Presence:
  Scrittura`); colonna «DND» nell'elenco; il tipo di tasto «Non disturbare» nei tasti del
  telefono. Stesse regole e permessi del pannello.
- I test che contano i moduli (21) passano a 22 di proposito.

## 14. Sicurezza e dati

- Tenant dalla credenziale (v1); `extension` sempre cercato nel tenant della credenziale; uno
  slug prefisso (`acme`, `acme-100`) non apre altri tenant (lo slug nei `UserEvent` si confronta
  esatto con l'elenco dei tenant).
- `*76{n}` e gli altri codici controllano chi chiama nel dialplan; un trunk o un altro tenant
  non diventa mai un interno (`caller_steps`).
- Le variabili del control context passano da `FILTER` come in `ygg-followme`; il server
  valida slug ed `extension` prima di creare il canale (`check_slug`, `check_identifier`).
- Il nome dello stato di device contiene solo slug e numero (identificatori): nessun carattere
  di `&` o `,` può allargare l'hint.
- Nessun numero esterno in gioco: log, audit ed eventi contengono solo interni.
- Nessuna porta nuova, AMI spento (controllo 13 di `check-security` invariato).
- Privacy: il non disturbare di un interno è visibile ai colleghi che mettono il suo `*76{n}`
  su un tasto BLF, come oggi lo è l'occupato del suo interno **[scelta mia]**.

## 15. Valori esatti

| Voce | Valore |
|---|---|
| modulo | `Presence`, «Presenza», «Non disturbare e stato manuale degli interni.»; seed 12: `tenant-admin` Scrittura, `privacy-admin` Nessuno; `Module::ALL` = 22 (ultimo) |
| chiave AstDB | `ygg/{slug}/dnd/{n}`, `1` attivo, `0` spento, assente = spento |
| stato di device | `Custom:ygg-dnd-{slug}-{n}` (interno) e `Custom:ygg-dnd-{slug}-{p}` (postazione); `INUSE` / `NOT_INUSE`. Per le code (fix round 1): `Custom:ygg-dndq-{slug}-{n}`, `INUSE` / `UNAVAILABLE` |
| codici | `*76` inverte, `*78` attiva, `*79` disattiva, `*76{n}` inverte (tasto); in `SERVICE_CODES` (`*76`, `*78`, `*79`) |
| hint | `exten => *76{n},hint,Custom:ygg-dnd-{slug}-{n}` nel context interno, per interni e postazioni; `sys_agent`: `PJSIP/…&Custom:ygg-dndq-{slug}-{n}` (con la postazione se c'è; fix round 1) |
| context | `tenant-{slug}-sys_dnd` (exten = interno, `YGG_DND_OP`), `tenant-{slug}-sys_dndset` (subroutine, exten = interno, `ARG1` valore, `ARG2` origine, `ARG3` `req`); `ygg-dnd` (control context) |
| eventi del dialplan | `UserEvent(YggDnd,slug: …,extension: …,dnd: 0\|1,prev: 0\|1,source: phone\|api\|panel\|tui\|sync,req: …)`, `UserEvent(YggDndDesk,req: …,status: ok\|error)` |
| marcatore dello storico | `UserEvent(YggStep,kind: dnd,extension: {n})`; passo `dnd` |
| occupato | `Hangup(17)` |
| suoni | `do-not-disturb` poi `activated` / `de-activated` |
| tasto | `ServiceCode::Dnd`, serde `dnd`, etichetta «Non disturbare», `KeyAction::Blf { number: "*76{linea 1}" }` |
| collezione | `presence`, `_id` = interno; campi `dnd`, `dnd_changed_at`, `dnd_source`, `status`, `status_changed_at`; backup: stato |
| stati manuali | `available` («Disponibile»), `away` («Assente»), `meeting` («In riunione»), `break` («In pausa»), `out_of_office` («Fuori ufficio») |
| rotte | `GET /api/v1/presence`, `GET /api/v1/presence/{extension}`, `PATCH /api/v1/presence/{extension}` |
| errori | `presence_unavailable` (503) più quelli comuni |
| audit | `presence.dnd`, `presence.status` |
| evento | `presence.changed` (`Presence: Elenco`); `extension.state` + `dnd`, `desk` |
| attesa del control context | 5 s, poi 503 |
| riallineamento | a ogni connessione ad ARI e ogni 300 s; chiave orfana cancellata dopo due giri |
| e2e | sezione `f4f`, `[f4f]=16c` in `e2e_select`, dopo la `f4e` e prima della 17; interni 166, 167 e 168 (porte 5118, 5119 e 5120), postazione 169 (porta 5121), applicazioni `f4f-crm` (`Presence: Scrittura`, `Extensions: Elenco`, `Cdr: Lettura`) e `f4f-lettore` (`Extensions: Elenco`), prefisso `f4f_`; tutti verificati liberi nell'intero script (il Task 9 li cambia se non lo sono) |

## 16. Test (Rust)

- **Generatore** (`yggdrasil-telephony`): `dnd_check_after_filter_before_follow_me`;
  `dnd_exit_voicemail`, `dnd_exit_follow_me_final_step`, `dnd_exit_busy`;
  `dnd_check_in_phone_steps` (ring group e passo del follow-me), `no_dnd_check_in_c2cring`;
  `sys_agent_hint_has_dnd_state`; `dnd_codes_and_hints` (codici, `sys_dnd`, `sys_dndset`, hint
  per interni e postazioni, nessuno per numeri non identificatori); `dnd_codes_are_service_codes`
  (`*76{n}` mai rotta in uscita); `hotdesk_login_logout_copy_dnd`; `ygg_dnd_control_context`;
  `no_dnd_for_desks`; i test del pezzo 4 (`no_bare_dial`, `hangup_keeps_dial_cause`,
  `inherited_vars_complete`) verdi; snapshot riaccettati con le sole aggiunte.
- **Provisioning**: `dnd_key_resolves_to_blf_on_line_one`, `dnd_key_orphan_without_line`,
  una prova per produttore con la riga del non disturbare locale (solo quelli confermati dal
  Task 1) e il BLF del tasto; `feature_key_sync_never_enabled`.
- **ARI**: `dnd_control_request` (variabili, filtri, risposta `YggDnd` con `req`, timeout).
- **RBAC**: `presence_module`; seed 12 idempotente e reversibile; conteggi a 22.
- **Servizio** (`services::presence`): `scope_all_and_only`, `set_dnd_waits_for_reply`,
  `set_dnd_same_value_still_written` (richiesta inviata, nessun audit con `prev` uguale, copia riallineata con `source: sync` se era indietro), `set_dnd_unavailable_changes_nothing`, `status_without_asterisk`,
  `patch_both_dnd_first`, `phone_event_updates_copy_and_publishes`, `duplicate_req_not_republished`,
  `reconcile_follow_key`, `reconcile_seed_from_copy`, `reconcile_orphan_two_rounds`,
  `reconcile_desk_lights`, `delete_extension_clears`, `audit_only_real_changes`.
- **Eventi**: `presence_changed_catalog`, `presence_snapshot_only_with_permission`,
  `extension_state_dnd_and_desk`, `desk_activity_counts_for_occupant`,
  `desk_registered_counts_for_occupant`, `other_tenant_never_receives`.
- **v1**: 200/401/403 per rotta, 404 (inesistente, postazione, altro tenant), 422 del §9.5,
  503 senza ARI, inventario OpenAPI, filtri dell'elenco, cursore.
- **Storico**: `cdr_dnd::*` sulle fixture del Task 1 (passo `dnd`, esiti casella, ring group,
  occupato).
- **Pannello e TUI**: la scheda e il distintivo con i permessi (letture, scrittura, nascosta),
  il tipo di tasto; i test di inventario delle server function.

## 17. Comportamenti di Asterisk 22.11 da provare (Task 1)

Prova su Asterisk reale come quelle dei pezzi 4 e 5, con lo script in
`packaging/test/sipp/spike-presence-dnd/` e il resoconto in
`docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`. Ogni voce ha un ripiego deciso ora; un
esito senza ripiego ferma l'esecutore, che chiede al coordinatore.

| | Cosa | Atteso | Ripiego se fallisce |
|---|---|---|---|
| V1 | SUBSCRIBE `Event: as-feature-event` di un telefono (SIPp) | 489 Bad Event, nessuna sottoscrizione; una riga d'avviso nel log per SUBSCRIBE | nessuno da applicare: è la conferma del §8.1 (se Asterisk accettasse il pacchetto, ci si ferma e si chiede: la scelta del §8.2 andrebbe rivista) |
| V2 | hint `*76{n}` su `Custom:ygg-dnd-…`; `Set(DEVICE_STATE(Custom:…)=INUSE/NOT_INUSE)`; SUBSCRIBE `Event: dialog` di SIPp su `*76{n}`; riavvio di Asterisk | NOTIFY `confirmed` con `INUSE`, `terminated` con `NOT_INUSE`; dopo il riavvio lo stato resta e un nuovo SUBSCRIBE lo riceve | se lo stato non sopravvive al riavvio: la riconciliazione del §6.5 (a ogni connessione ad ARI) riscrive la spia di ogni interno dalla chiave, con un'operazione `light` di `ygg-dnd` |
| V3 | control context `ygg-dnd` via ARI (`on`, `off`, `seed`, `desk`, `clear`) | chiave, spia e `UserEvent(YggDnd,…)` con `req` sul WebSocket dell'app degli eventi | nessuno (stesso meccanismo di `ygg-followme`): un fallimento ferma e si chiede |
| V4 | chiamata a un interno in non disturbare, con e senza casella, con follow-me attivo con passo finale, con l'app `yggdrasil-calls` connessa | nessun INVITE ai telefoni né alla postazione; nessun `StasisStart` della gamba; casella con saluto «non disponibile» / ring group del passo finale / 486 a chi chiama | nessuno: il controllo è dialplan prima del `Gosub`; un fallimento ferma e si chiede |
| V5 | operatore di coda in non disturbare: hint di `sys_agent` combinato con `Custom:` | la coda non lo fa squillare (`ringinuse = no`), non lo mette in pausa, chiama gli altri | solo il `GotoIf` nell'exten di `sys_agent` (`Hangup(17)`): la coda prova l'operatore e passa al successivo; con `autopause` spenta nessuna pausa (scritto nel README) |
| V6 | membro di ring group in non disturbare | la sua gamba chiude con 17 senza INVITE, gli altri squillano, il ring group non finisce prima | nessuno: un fallimento ferma e si chiede |
| V7 | postazione: `*11` copia lo stato dell'occupante sulla spia di `*76{p}`, `*12` la spegne, `*76` dal telefono della postazione agisce sull'occupante e aggiorna le due spie | NOTIFY sulle due sottoscrizioni | se `DEVICE_STATE` non si scrive dentro `sys_hotdesk`: la spia della postazione la aggiorna solo il server (`desk` dopo ogni `YggHotDesk`), con un ritardo |
| V8 | suoni `do-not-disturb`, `activated`, `de-activated` nei pacchetti installati dall'installatore (lingua del tenant) | presenti | solo `activated` / `de-activated` |
| V9 | sequenze ARI (`subscribeAll`) delle scene dello storico | registrate come fixture | nessuno (servono al Task 5) |

Fixture in `crates/yggdrasil-server/tests/fixtures/cdr/dnd/<scena>.jsonl`: `dnd_voicemail`,
`dnd_busy`, `dnd_follow_me_final`, `dnd_ring_group_member`, `dnd_queue_agent`,
`dnd_toggle_code`.

Nota del 2026-12-10 (Task 1, esiti): resoconto in
`docs/progress/tasks/2026-12-10-prova-presenza-dnd.md`, script in
`packaging/test/sipp/spike-presence-dnd/`.
- **REALIZZABILE**: V1 (489 Bad Event e l'avviso «No registered subscribe handler for event
  as-feature-event», nessuna sottoscrizione), V2 (lo stato `Custom:` resta dopo
  `core restart now`: niente `light`), V4, V5 (operatore `In use`, mai provato né in pausa;
  tutti in DND: uscita a tempo), V7, V8 (`it` ed `en`, wav e g722) e V9.
- **REALIZZABILE CON AVVERTENZA**:
  - V3: i nomi degli eventi di risposta, come nella nota del §6.4;
  - V6: con tutti i membri in DND il `Dial` del ring group finisce subito con `BUSY`, e chi
    chiama riceve 486 senza squillo; con un membro in DND e gli altri senza risposta, il
    ring group squilla per tutto il tempo e chi chiama riceve 486 (causa 17), come con un
    membro occupato.
- Nessun ripiego applicato.

Nelle fixture `dnd_ring_group_member` e `dnd_queue_agent` non c'è il marcatore `dnd`. Il
membro in DND si vede solo dalla gamba `Local/m{i}` chiusa con la causa 17; l'operatore non
compare. In `dnd_follow_me_final` il passo finale è il ring group 600, non una coda.

In più, il Task 1 verifica **sulla documentazione ufficiale** di ogni produttore (guide
dell'amministratore e riferimenti dei parametri di provisioning) il parametro del non
disturbare locale del §8.3 e lo scrive nel resoconto con la fonte; un parametro non confermato
applica il ripiego del §8.3.

## 18. Prova end-to-end: sezione f4f

Su debian-12 e alpine-3.22, dopo la `f4e`, chiedendo solo la `16c` (`[f4f]=16c`). Usa gli aiuti
esistenti (`sipp_relay`, `v1`, `ari_curl`, `check`, `subscribe.xml`, `vmphone.py`, il client
`f4c-ws.py`, che la sezione riscrive se la `f4c` è saltata). Diagnostica stampata **prima** di
ogni `check`; i token non compaiono mai nel log.

1. **Preparazione**: interni 166 (con casella, `vm_on_no_answer`), 167 e 168, postazione 169;
   telefoni sulle porte 5118-5121 verificate libere; applicazioni `f4f-crm` e `f4f-lettore`;
   client di eventi con `f4f-crm` sottoscritto a `presence.*` ed `extension.state`.
2. **Permessi e contratto**: `GET /api/v1/permissions/modules` contiene `Presence`; l'OpenAPI ha
   le tre rotte; `GET /api/v1/presence` senza token 401, con `f4f-lettore` 403;
   `PATCH /api/v1/presence/166 {"status":"sleeping"}` 422 su `status`; `{}` 422;
   `PATCH /api/v1/presence/999` 404; postazione 169 404.
3. **Codice dal telefono**: 166 chiama `*78` → 200, suono; `presence.changed` con `dnd: true`,
   `source: phone`; `extension.state` di 166 con `dnd: true`; `GET /api/v1/presence/166` →
   `dnd: true`; `database show ygg/acme/dnd` ha `166 : 1`.
4. **Spia**: un SUBSCRIBE (`subscribe.xml`) di 166 su `*76166` riceve un NOTIFY con lo stato
   `confirmed`; dopo `*79` il NOTIFY dice `terminated`.
5. **Chiamata in non disturbare**: con il non disturbare attivo, 167 chiama 166 → nessun INVITE
   al telefono di 166 (il suo SIPp non riceve nulla), la casella risponde (saluto «non
   disponibile»); lo storico ha il passo `dnd`; `call.*` con lo stesso `id`.
6. **Occupato**: 168 senza casella in non disturbare (dall'API: `PATCH {"dnd": true}` → 200,
   `presence.changed` `source: api`, audit `presence.dnd`), 167 chiama 168 → 486.
7. **Ring group**: ring group con 166 e 167, 166 in non disturbare, chiamata da 168 → squilla
   solo 167, che risponde.
8. **Dall'API il telefono si allinea**: `PATCH /api/v1/presence/166 {"dnd": false}` → 200; il
   SUBSCRIBE su `*76166` riceve `terminated`; una chiamata da 167 fa squillare 166.
9. **`*76{n}` di un altro**: 167 chiama `*76166` → rifiuto, nessun cambio.
10. **Postazione**: 167 entra nella postazione 169 (`*11` con il PIN); `extension.state` di 167
    con `desk: "169"`; 167 attiva il non disturbare dal telefono della postazione con `*76` →
    `presence.changed` di 167; il SUBSCRIBE su `*76169` riceve `confirmed`; una chiamata a 167
    non fa squillare né il telefono di 167 né la postazione; `*12` → la spia della postazione si
    spegne, quella di 167 resta accesa.
11. **Stato manuale**: `PATCH /api/v1/presence/167 {"status":"meeting"}` → 200,
    `presence.changed` con `changed: ["status"]`; l'instradamento non cambia (dopo `*79`, la
    chiamata a 167 squilla).
12. **Riavvio**: con 166 in non disturbare, riavvio del servizio `yggdrasil` → copia, chiave e
    spia invariate; riavvio di Asterisk → lo stato resta (V2 o il suo ripiego) e
    `GET /api/v1/presence/166` dice `dnd: true`.
13. **Riservatezza e tenant**: un client di eventi del tenant `beta` non riceve
    `presence.changed` di `acme`; le voci d'audit `presence.*` ci sono solo per i cambi
    dell'API.

Le 16x, la f4c, la f4d e la f4e restano invariate: giro completo senza `E2E_SECTIONS` su
debian-12 e alpine-3.22.

## 19. Documenti

README (presenza e non disturbare: modello, codici, tasto, comportamento su ring group, code,
follow-me, filtro, postazioni, paging e click-to-call; tabella dei produttori con chi resta
fuori; stato manuale; permessi), packaging/README (sezione `f4f`, prova `spike-presence-dnd`),
resoconto del Task 1, JOURNAL, STATE (prossima azione: pezzo 7), roadmap (Fase 4: pezzo 6
chiuso). La scomposizione si tocca solo se cambia il perimetro di un pezzo successivo (pezzi 10 e
11 usano `PresenceScope::Only`).

## 20. Lasciato a chi costruisce

Testo esatto dei context (purché nomi, passi e ordine restino), struttura interna di
`services::presence` e del task degli eventi, nomi dei tipi interni non citati nel piano, forma
dello script della prova, disposizione della scheda «Presenza» con i componenti rust-ui già
usati dalle schede dell'interno (interruttore e scelta come nel follow-me), nomi dei test non
elencati nel piano.

## 21. Approcci considerati

### 21.1 Allineamento con i telefoni

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | sincronizzazione nativa (`as-feature-event`) | il tasto e l'icona DND del telefono restano quelli del produttore | Asterisk 22 risponde 489; servirebbe un modulo C di Asterisk o un proxy SIP: ADR nuova, superficie SIP nuova, test con telefoni veri |
| B | DND locale del telefono con i codici `on_code`/`off_code` | nessun tasto da configurare | allinea in un solo verso: la Web CTI spegne il DND del centralino e il telefono continua a rifiutare (due stati divergenti) |
| **C** | un solo DND (del centralino), DND locale spento dal provisioning, tasto BLF su uno stato `Custom:` | allineato nei due sensi con meccanismi già usati (hint, BLF, AstDB, provisioning dei tasti); vale per cinque produttori su sei | l'icona DND nativa del telefono non si usa; il tasto va configurato; Gigaset fuori |

Scelta: **C**.

### 21.2 Dove sta lo stato del non disturbare

| | Cosa | Contro |
|---|---|---|
| **a** | AstDB fa fede (chiave scritta dal dialplan), copia in MongoDB, spia `Custom:` scritta nello stesso passo | una copia da riallineare (come follow-me, filtro, postazioni) |
| b | MongoDB fa fede, il server scrive AstDB | i codici dal telefono dovrebbero passare dal server (una chiamata in Stasis per un `*78`) o scrivere due fonti |
| c | solo lo stato di device `Custom:` (letto anche dal dialplan con `DEVICE_STATE`) | lettura dal server meno comoda; il valore d'uso del device diventa la fonte di verità dell'instradamento |

Scelta: **a**.

### 21.3 Destinazione con il non disturbare

| | Cosa | Contro |
|---|---|---|
| a | sempre occupato | un utente con la casella perde i messaggi |
| **b** | l'uscita di «nessuna risposta» dell'interno: passo finale del follow-me attivo, poi casella «non disponibile», poi occupato | i passi intermedi del follow-me (colleghi, cellulare) non si provano |
| c | il follow-me intero senza i telefoni | il cellulare dell'utente squilla mentre ha chiesto di non essere disturbato; attese senza squillo all'inizio della catena |

Scelta: **b**.

### 21.4 ADR

Nessuna ADR nuova: il pezzo usa meccanismi già decisi (control context via ARI, chiavi AstDB con
copia in MongoDB, hint e BLF, eventi del pezzo 3, dialplan prima del `Gosub` di `sys_dial`
dell'ADR-0005). L'unico vincolo nuovo trovato (Asterisk senza `as-feature-event`) porta a
un'ADR solo se lo si vuole superare (approccio A), e questo pezzo non lo fa. Se V1 mostrasse che
Asterisk accetta il pacchetto, ci si ferma e si chiede (§17).

## 22. Review Focus

1. **Stati divergenti**: chiave, copia e spia dopo un errore a metà (`sys_dndset` interrotto,
   evento `YggDnd` perso, server fermo durante un `*76`, riavvio di Asterisk). Atteso: la
   riconciliazione riallinea entro un giro; la v1 non risponde 200 senza il `YggDnd` della sua
   richiesta.
2. **Squilli in non disturbare**: postazione occupata, cellulare «insieme», contatti multipli,
   membri di ring group, operatori di coda, passo «interno» del follow-me di un altro interno,
   trasferimenti e consultazioni del pezzo 5. Atteso: nessun INVITE; il click-to-call di chi è
   in non disturbare squilla.
3. **Chi comanda**: `*76{n}` da un altro interno, da un trunk, da una postazione libera, da
   un altro tenant con slug prefisso; `Only` con un altro interno. Atteso: rifiuto o 404.
4. **Eventi**: `presence.changed` solo al tenant e a `Presence: Elenco`; nessun doppione per lo
   stesso `req`; `extension.state` con `dnd` e `desk` coerente con la postazione.
5. **Provisioning**: nessun parametro inventato; la feature key sync mai accesa; il tasto
   orfano senza linea.

## 23. Scelte prese in autonomia

1. Ruling: un solo non disturbare, quello del centralino, con il DND locale dei telefoni spento
   dal provisioning e un tasto BLF su uno stato `Custom:` (approccio C) — Asterisk 22 non
   gestisce `as-feature-event` e i codici `on_code`/`off_code` allineano in un solo verso; così
   telefono, Web CTI e API vedono lo stesso stato — costo: l'icona DND nativa non si usa, il
   tasto va messo nel profilo del telefono, Gigaset resta con i soli codici.
2. Ruling: nessuna ADR nuova — il pezzo non introduce meccanismi nuovi; la sincronizzazione
   nativa (che la richiederebbe) va nel backlog — costo: se l'utente vuole l'icona nativa, serve
   un pezzo con un'ADR.
3. Ruling: AstDB fa fede, MongoDB tiene la copia, la spia si scrive nello stesso passo del
   dialplan, e solo il dialplan scrive la chiave — è il modello di follow-me, filtro e
   postazioni; un solo evento `YggDnd` per ogni cambio — costo: un control context in più.
4. Ruling: codici `*76`, `*78`, `*79` e `*76{n}` per il tasto — sono i codici dei centralini
   Asterisk più diffusi e sono liberi nel context interno — costo: tre codici di servizio in più.
5. Ruling: con il non disturbare la chiamata va all'uscita di «nessuna risposta» (passo finale
   del follow-me attivo, poi casella «non disponibile», poi occupato con 17) — è quello che la
   scomposizione chiama «destinazione di nessuna risposta», senza far squillare nulla — costo: i
   passi intermedi del follow-me non si provano in non disturbare.
6. Ruling: il filtro segretaria resta prima del non disturbare — la segretaria continua a
   ricevere le chiamate filtrate; quella che passa con `*48` trova il non disturbare — costo:
   una segretaria non può superare il non disturbare (backlog: eccezioni).
7. Ruling: il non disturbare vale per ring group (membro saltato) e code (operatore saltato con
   l'hint combinato), non per paging, intercom e click-to-call — chi non vuole essere disturbato
   non squilla nei gruppi; gli annunci e le chiamate avviate da sé restano — costo: un utente che
   vuole il silenzio totale deve uscire dalle code a mano (`*45`).
8. Ruling: il non disturbare non cambia `status` di `extension.state`; campo `dnd` a parte — gli
   integratori del pezzo 3 leggono `status` come attività del telefono — costo: chi vuole un solo
   colore combina due campi.
9. Ruling: la spia di un interno sui BLF dei colleghi resta quella delle chiamate; il non
   disturbare si vede sul tasto `*76{n}` — `idle`/`busy` della spia non cambia significato —
   costo: un collega che vuole vedere il DND di un altro mette un BLF su `*76{n}`.
10. Ruling: postazioni senza non disturbare proprio; quello dell'occupante lo segue sulla spia e
    nei comandi; `extension.state` conta la postazione occupata con il campo `desk` — chiude
    il caso rimandato dal pezzo 3 — costo: due passi in più in `sys_hotdesk` e l'operazione
    `desk` dopo gli accessi dal pannello.
11. Ruling: stato manuale con cinque valori fissi, nessun testo libero e nessuna scadenza — dati
    controllati, niente dati personali nel testo — costo: chi vuole «torno alle 15» aspetta il
    backlog.
12. Ruling: presenza per interno (collezione `presence`, `_id` = numero), non per utente — un
    utente ha al più un interno, e le applicazioni e il dialplan ragionano per interni — costo:
    un utente senza interno non ha presenza.
13. Ruling: modulo `Presence` con `Elenco`, `Lettura`, `Scrittura`; seed 12 come `CallControl`
    — permesso dedicato, concedibile alle applicazioni — costo: un modulo in più nel catalogo.
14. Ruling (builder check): `PATCH` con lo stesso `dnd` scrive comunque in Asterisk; audit ed
    evento solo per i cambi veri (`prev` della risposta, copia) — la copia può essere indietro,
    e un 200 deve voler dire «la chiave vale così» — costo: un `PATCH` di `dnd` chiede sempre
    ARI.
15. Ruling: audit solo per i cambi da v1, pannello e TUI; quelli dal telefono negli eventi — come
    `*21` e `*47` — costo: per sapere chi ha premuto il tasto si guardano gli eventi.
16. Ruling: riga del DND locale sempre scritta, solo con parametri confermati dalla guida del
    produttore; senza conferma solo tasto e codici — mai parametri inventati nei file dei
    telefoni — costo: un produttore può restare «allineato solo col tasto».
17. Ruling: passo `dnd` nello storico solo per le chiamate dirette — spiega perché una chiamata
    è andata in casella senza squillare — costo: un ring group non dice quali membri ha saltato.
18. Ruling: prova su Asterisk come Task 1, con un ripiego per ogni voce salvo V1 (che
    confermerebbe o smentirebbe il §8.1), V3, V4 e V6 — è la parte che i test Rust non coprono,
    e i pezzi 4 e 5 l'hanno fatta così — costo: un task senza codice di prodotto prima degli
    altri.
19. Ruling: interni 166, 167, 168 e postazione 169, porte 5118-5121 nella f4f — accanto a quelli
    della f4e e da verificare liberi — costo nullo.
20. Ruling (builder check): il controllo del non disturbare sta in una variante di `phone_steps`
    usata da membri dei ring group, passi «interno» del follow-me di un altro interno e gambe
    delle segretarie; ritorno dal parcheggio, follow-me dell'interno stesso e click-to-call
    senza — chi ha parcheggiato riprende la sua chiamata, e una segretaria in non disturbare non
    vuole squillare — costo: due varianti della stessa funzione nel generatore.
21. Ruling (builder check): per una coda l'operatore in non disturbare vale come occupato; con
    tutti in non disturbare chi entra aspetta fino all'uscita a tempo — è il comportamento di una
    coda con tutti gli operatori occupati, senza toccare `joinempty` — costo: una coda senza
    `max_wait_s` tiene chi chiama finché qualcuno esce dal non disturbare.
22. Ruling (builder check): `dnd` e `desk` di `extension.state` con `Extensions: Elenco`, lo
    `state` della risorsa con `Presence: Lettura`; lo stato manuale solo con `Presence` — sono
    dati di instradamento, non personali, e il pezzo 3 ha una vista sola — costo: chi ha solo
    `Extensions: Elenco` vede il non disturbare ma non lo stato manuale.
