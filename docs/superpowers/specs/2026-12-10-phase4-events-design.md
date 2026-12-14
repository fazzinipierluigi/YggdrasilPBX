# Eventi in tempo reale: WebSocket v1 (Fase 4, pezzo 3) — spec

Data: 2026-12-10. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 3 — Eventi in tempo reale (WebSocket)». Parte da `develop` **dopo il merge del pezzo 2**
(`feat/phase4-apps-tokens`: applicazioni, token, ingresso Bearer, storico e chiamate attive nella
v1) e dopo i commit di questa spec e del suo piano; branch `feat/phase4-events`. Nessuna
migrazione, nessun seed nuovo, nessuna collezione nuova: lo stato degli eventi vive nella memoria
del processo. Sezione di prova **f4c**.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
progettista, segnate **[scelta mia]** e raccolte in fondo nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Con il pezzo 2 un programma legge le chiamate attive e lo storico, ma solo chiedendo: per sapere
che un interno squilla dovrebbe interrogare il centralino ogni secondo. Questo pezzo dà a
un'applicazione (e alla sessione del pannello) un **flusso di eventi** del proprio tenant: una
chiamata comincia, squilla, viene risposta, messa in attesa, trasferita, finisce; un interno si
registra, squilla, è occupato, torna libero. Il modello degli eventi è **uno solo**: lo stesso
userà il pezzo 9 per i webhook e il pezzo 11 per la Web CTI, sullo stesso bus interno.

Successo: uno sviluppatore apre `wss://<centralino>/api/v1/events`, manda il token nel primo
messaggio, si iscrive a `call.*`, e vede comparire la chiamata in arrivo con il numero del
chiamante mascherato se il token non ha `PersonalData: Lettura`, con lo stesso `id` che dopo la
fine ritrova in `GET /api/v1/cdr/{id}`.

## 2. Obiettivi

1. **Modello degli eventi** unico per WebSocket e futuri webhook: busta (`id`, `type`, `at`,
   `tenant`, `data`), catalogo dei tipi con il permesso che ciascuno chiede, schemi nell'OpenAPI.
2. **Ciclo di vita della chiamata**: `call.started`, `call.ringing`, `call.answered`,
   `call.held`, `call.resumed`, `call.transferred`, `call.ended`, con **gli stessi campi e le
   stesse censure dello storico** (stessa funzione che costruisce il record, stessa `censor`).
3. **Stato degli interni**: `extension.state` con registrazione (registrato o no) e attività
   (libero, squilla, occupato).
4. **`GET /api/v1/events` in WebSocket**: ingresso con il Bearer nell'intestazione, con la
   sessione del pannello (stessa origine) o con il token nel **primo messaggio**, mai nella query;
   sottoscrizione per tipo; istantanea iniziale; heartbeat; ripresa dopo una disconnessione breve.
5. **Filtro per tenant e permessi**: un evento arriva solo al tenant della chiamata o
   dell'interno, solo a chi ha il permesso del suo tipo, con i numeri esterni completi solo a chi
   ha `PersonalData: Lettura`. Credenziale revocata o scaduta: la connessione si chiude.
6. **Nasce dagli eventi ARI che il server riceve già** (WebSocket `/ari/events` con
   `subscribeAll`) e dallo stato degli endpoint, senza nuove connessioni ad Asterisk.
7. **Prova end-to-end** `f4c` su debian-12 e alpine-3.22 con un client WebSocket da riga di
   comando.

## 3. Non obiettivi (questo pezzo)

- **Webhook** (sottoscrizioni, firma, consegne): pezzo 9. Qui solo il modello che useranno.
- **Comandi sulle chiamate** e **chiamate in Stasis**: pezzi 4 e 5 (vedi §8, cosa c'è ora e cosa
  arriva dopo).
- **Presenza, non disturbare, stato manuale**: pezzo 6 (tipi `presence.*` riservati, §6.4).
- **Postazioni condivise nello stato degli interni** (occupante di una postazione che telefona
  dal telefono della postazione): pezzo 6, che le cita espressamente **[scelta mia]**.
- **Viste nel pannello o nella TUI** (§13).
- **Eventi della piattaforma** (tutti i tenant insieme): nessuno; la piattaforma vede le chiamate
  attive con `GET /api/v1/platform/calls/active` del pezzo 2.
- **Eventi di configurazione** (interno creato, rotta cambiata) e di **voicemail**: backlog della
  Fase 11 se emergono richieste; il catalogo si allarga con aggiunte compatibili.
- **Persistenza degli eventi** oltre la finestra di ripresa (§10.5): nessun archivio; lo storico
  è il CDR.

## 4. Anti-obiettivi

- Un evento che porta dati di un altro tenant, o un numero esterno in chiaro a chi non ha
  `PersonalData: Lettura`, anche durante la ripresa o nell'istantanea iniziale.
- Un token nella query string, nei log, nei messaggi di chiusura o negli eventi stessi.
- Un token revocato, scaduto, o di un'applicazione sospesa o cancellata che continua a ricevere
  eventi su una connessione già aperta.
- Una pagina di un altro sito che apre il WebSocket con il cookie del pannello dell'utente
  (*cross-site WebSocket hijacking*).
- Un client lento o fermo che fa crescere la memoria del server, o che rallenta il registro
  chiamate.
- Un registro chiamate che cambia comportamento perché ora esistono gli eventi.

## 5. Stato attuale (dal codice del pezzo 2)

- **ARI**: `yggdrasil_ari::run_events` apre un WebSocket su `/ari/events?app=…&subscribeAll=true`,
  legge `GET /ari/channels` a ogni connessione, pubblica le chiamate attive per canale su un
  `watch` (`AppState.active_calls`, `ActiveCalls::Known(Vec<ActiveCall>)` / `Unavailable`) e,
  per il registro chiamate, inoltra eventi tipizzati (`CallEvent::{Connected, Disconnected,
  Event}`, `AriCallEvent`: `ChannelCreated`, `ChannelStateChange`, `ChannelHangupRequest`,
  `ChannelDestroyed`, `Dial`, `ChannelUserevent`, `ChannelVarset`, `ChannelEnteredBridge`,
  `ChannelLeftBridge`, `BridgeBlindTransfer`, `BridgeAttendedTransfer`). Non interpreta
  `ChannelHold`, `ChannelUnhold` né `EndpointStateChange`.
- **Catena in `lifecycle.rs`**: `run_events` → `services::hotdesk::run_hotdesk_events` (specchio
  delle postazioni) → `cdr::writer::run_cdr_with_recordings`, su canali `mpsc` non limitati.
- **Registro chiamate**: `cdr::collector::Collector` è puro: raggruppa i canali per `linkedid`,
  costruisce il percorso (squilli, trasferimenti ciechi e assistiti, code, IVR, parcheggio, …) e
  restituisce `CompletedCall` alla chiusura (`OpenCall::finish`). `cdr::writer::to_record(mongo,
  slugs, call)` (pubblica) risolve tenant, parti (interno, numero del tenant, esterno), nomi dalla
  rubrica e passi, e dà il `CdrRecord` con `id` = `linkedid`. `services::cdr::censor(record,
  settings, numbers_visible)` è la censura dello storico. `api_v1::cdr::{CdrView, PartyView,
  StepView}` sono le viste v1.
- **Chiamate attive**: `services::active_calls` (`tenant_calls`, `mask_call`, `calls_of_tenant`)
  con la censura per canale del pezzo 2.
- **Registrazione degli endpoint**: `services::registration::states` legge `GET
  /ari/endpoints/PJSIP` a ogni richiesta (pagine di interni e trunk); `AriEndpoint { technology,
  resource, state }`.
- **Hint**: il dialplan generato ha `exten => {n},hint,PJSIP/{slug}-{n}[&Custom:yggat-{slug}-{n}]`
  (BLF dei telefoni, `config_gen.rs::extension_hint`). Lo stato del device PJSIP di Asterisk
  deriva dai canali dell'endpoint.
- **v1**: estrattore `V1Tenant { ctx, caller: V1Caller }` con Bearer, sessione, limiti di
  frequenza, `Yggdrasil-Tenant`, segnalazione dei token sbagliati
  (`security::runner::spawn_api_token_failure`); `crate::ui_auth::cross_site_headers` per il
  controllo d'origine; `services::applications::authenticate_token`; `crate::auth::
  tenant_principal` per la sessione; inventario `V1_ROUTES`, `ApiDoc`, `SelfRoute`.
- **Nessun WebSocket servito** dal server: `axum` ha la feature `ws` solo come dipendenza di
  sviluppo di `yggdrasil-ari`. `tokio-tungstenite` è già nel workspace.
- **Stato condiviso**: `AppState` si costruisce a mano in 87 file di test; `ServicesShared`
  (`Clone + Default`) va sia ad `AppState.services` sia a `run_with_asterisk`.
- **Container di prova**: `python3` (solo libreria standard), `curl` 7.88 su debian-12 (senza
  WebSocket), nessun client WebSocket installato.

## 6. Modello degli eventi

### 6.1 Busta

Ogni evento è un oggetto JSON:

```json
{
  "id": "18c3f0a2b-42",
  "type": "call.ringing",
  "at": "2026-12-10T09:15:02.123Z",
  "tenant": "acme",
  "data": { "...": "..." }
}
```

- `id`: opaco per il client, crescente nel processo; nasce da un numero del processo e da un
  contatore (`<boot>-<seq>`), così un id di prima di un riavvio non si confonde con uno nuovo
  **[scelta mia]**.
- `type`: un tipo del catalogo (§6.2); `at`: istante RFC 3339 in UTC dell'evento ARI che l'ha
  prodotto (o del server se ARI non lo dà).
- `tenant`: lo slug (mai l'id interno).
- Questa busta è **anche il corpo dei webhook del pezzo 9**; sul WebSocket viaggia dentro un
  messaggio `{"type": "event", "event": {…}}` (§10.3) **[scelta mia]**.
- Nessun campo è garantito oltre quelli scritti qui: dentro `v1` si aggiungono solo campi nuovi
  (convenzioni della scomposizione).

### 6.2 Catalogo

| Tipo | Quando | Permesso |
|---|---|---|
| `call.started` | prima apparizione di una chiamata (nuovo `linkedid`) | ActiveCalls: Elenco |
| `call.ringing` | inizia uno squillo (nuovo passo `ring` del percorso) | ActiveCalls: Elenco |
| `call.answered` | la chiamata è risposta per la prima volta | ActiveCalls: Elenco |
| `call.held` | un canale della chiamata va in attesa (`ChannelHold`) | ActiveCalls: Elenco |
| `call.resumed` | il canale torna dall'attesa (`ChannelUnhold`) | ActiveCalls: Elenco |
| `call.transferred` | nuovo passo `transfer` (cieco o assistito) | ActiveCalls: Elenco |
| `call.ended` | la chiamata si chiude (anche interrotta) | ActiveCalls: Elenco |
| `extension.state` | cambia registrazione o attività di un interno | Extensions: Elenco |

- **Nessun modulo RBAC nuovo**: ogni tipo chiede il modulo che già protegge lo stesso dato con le
  API di lettura (le chiamate in corso e lo stato degli interni) **[scelta mia]**.
- `call.ended` porta il riepilogo dello storico della chiamata appena osservata con lo stesso
  permesso delle altre fasi della chiamata, non `Cdr: Lettura`: è la fine di ciò che il client ha
  già visto in diretta **[scelta mia]**.
- Il catalogo è un elenco nel codice (`events::catalog::CATALOG`), da cui nascono la risposta di
  `GET /api/v1/events/types`, il controllo della sottoscrizione e gli schemi dell'OpenAPI.

### 6.3 Dati delle chiamate

Ogni evento `call.*` ha in `data.call` la chiamata come la vede lo storico in quell'istante:

| Campo | Regole |
|---|---|
| `id` | `linkedid`: è l'`id` del record dello storico alla fine (`GET /api/v1/cdr/{id}`) |
| `direction` | `inbound`, `outbound`, `internal` (la stima dello storico in quell'istante) |
| `started_at`, `answered_at` | RFC 3339; `answered_at` `null` finché nessuno risponde |
| `caller`, `callee` | `PartyView` dello storico (`kind`, `number`, `name`, `e164`, `country`, `contact`) |
| `answered_by` | interno che ha risposto, o `null` |
| `ended_at`, `total_ms`, `talk_ms`, `outcome`, `incomplete` | solo in `call.ended`; prima `null` |

Campi in più per tipo:
- `call.ringing`: `data.step`, il passo `ring` nuovo come `StepView` dello storico (chi squilla:
  interno o numero esterno, mascherato come nei passi dello storico).
- `call.transferred`: `data.step`, il passo `transfer` (`subject` = destinazione, `from` =
  interno che ha trasferito), e `data.transfer` = `blind` o `attended` dall'evento ARI.
- `call.held`, `call.resumed`: `data.party`, la parte in attesa o ripresa come `PartyView`:
  l'interno se il canale è di un interno del tenant, altrimenti la parte esterna della chiamata
  (chiamante per `inbound`, chiamato per `outbound`).
- `call.ended`: `data.call` con tutti i campi di `CdrView` (stessi valori del record scritto).

Nota (2026-12-14, pezzo 11): `data.call` ha due campi in più, `transferred_out` e `transferred_in`,
liste di numeri di interno. `transferred_out`: gli interni che hanno lasciato la chiamata
trasferendola (`from` di un passo `transfer`, cieco o con consultazione, dal telefono o dall'API) e
non ci sono tornati (un passo `transfer` o `ring` successivo verso di loro li toglie).
`transferred_in`: gli interni che l'hanno ricevuta da un trasferimento e non l'hanno ceduta a loro
volta. Contano **solo i passi con esito `Success`**: un trasferimento fallito, non valido o senza
esito non cambia le parti. `caller`, `callee` e `answered_by` restano quelli dello storico; chi è
in `transferred_out` non è più una parte della chiamata in corso, chi è in `transferred_in` lo è.
Servono alla Web CTI e alla regola `CallScope::Only` dei comandi (chi ha trasferito non può
riagganciare la chiamata altrui). Nello schema OpenAPI i due campi compaiono come obbligatori.

**Come si costruiscono**: un `Collector` uguale a quello del registro chiamate, alimentato dagli
stessi eventi, dà per ogni chiamata aperta un'istantanea `CompletedCall` (`peek`, §11.1); la
stessa `cdr::writer::to_record` la risolve in `CdrRecord`, e la stessa `services::cdr::censor` ne
fa le due viste (§9.2). Così «stessi campi e mascheramenti dello storico» è vero per costruzione,
non per copia **[scelta mia]**. I passi interni del percorso (`steps` completi) non escono negli
eventi: si leggono dallo storico a chiamata finita.

`call.started` esce per ogni chiamata, anche quelle che non squillano mai un interno (IVR,
coda, voicemail diretta): serve a chi vuole aprire una scheda all'arrivo **[scelta mia]**.

Due chiamate escono dall'istantanea senza `call.ended`: la consultazione assorbita da un
trasferimento assistito e una chiamata il cui `call.ended` non si risolve entro 2 secondi. Un
client che le teneva aperte si riallinea con l'istantanea alla riconnessione o al `subscribe`
successivo. Un evento vero per questi due casi è nel backlog della Fase 11.

### 6.4 Stato degli interni

`extension.state`, in `data`:

| Campo | Regole |
|---|---|
| `extension` | numero dell'interno |
| `name` | nome visualizzato dell'interno (come nello storico) |
| `registered` | l'endpoint `{slug}-{n}` è `online` per Asterisk |

*Nota del 2026-12-14 (pezzo 12a):* `extension.state` ha anche `devices { phone, browser }`;
`registered` vale ora `devices.phone || devices.browser` (`phone`: l'endpoint `{slug}-{n}` o la
postazione che l'interno occupa è `online`; `browser`: lo è `{slug}-{n}.web`). La coppia che fa uscire
un evento diventa (`devices`, `status`) più `ringing`.
| `status` | `offline`, `idle`, `ringing`, `busy` |
| `ringing` | un canale dell'interno squilla (anche mentre è occupato) |

Regola dell'attività, uguale a quella con cui Asterisk calcola il device `PJSIP/{slug}-{n}` dei
suoi hint (stati dei canali → stato del device) **[scelta mia]**:
- si guardano i canali attivi dell'endpoint `{slug}-{n}` (`ActiveCall.endpoint`);
- canale `Ringing` → squilla; canale `Down` o `Rsrvd` → ignorato (come `NOT_INUSE`); ogni altro
  stato (`Ring`, `Up`, `Busy`, `Dialing`, …) → occupato;
- `status` = `busy` se c'è almeno un canale occupato, altrimenti `ringing` se uno squilla,
  altrimenti `idle` se registrato, altrimenti `offline`; `ringing` vale anche con `busy`
  (chiamata in attesa che squilla, utile a chi fa la risposta per assente).

Un evento esce solo quando cambia la coppia (`registered`, `status`) o `ringing`. Solo gli
interni del tenant (non trunk né postazioni); l'elenco degli interni si rilegge a ogni
connessione ad ARI, ogni 60 secondi e quando arriva un endpoint sconosciuto (al più una volta
ogni 10 secondi per tenant) **[scelta mia]**.

`presence.*` è riservato al pezzo 6 (stato manuale, non disturbare), che aggiungerà anche campi a
`extension.state` (per esempio `dnd`).

## 7. Da dove vengono gli eventi

- **Chiamate**: gli eventi ARI che il registro chiamate riceve già, più `ChannelHold` e
  `ChannelUnhold` (nuove varianti di `AriCallEvent`, che il collettore del registro ignora).
- **Registrazione**: `EndpointStateChange` (nuova variante, ignorata dal collettore e dallo
  specchio delle postazioni), in cui `yggdrasil-ari` traduce anche `PeerStatusChange` e
  `ContactStatusChange` (alla REGISTER di un telefono Asterisk 22.11 manda solo questi due, con
  lo stato nel campo `endpoint`: lo ha mostrato la prova f4c), e una lettura di `GET /ari/endpoints/PJSIP` a ogni connessione ad
  ARI e ogni 60 secondi (riallineamento: escono solo le differenze).
- **Attività degli interni**: il `watch` delle chiamate attive (`AppState.active_calls`) che già
  esiste. Gli hint del dialplan **non** si leggono: lo stato si calcola dalle stesse fonti da cui
  Asterisk calcola il device dell'hint (§6.4). L'ARI non elenca gli stati dei device `PJSIP/…`
  (`GET /deviceStates` dà solo quelli `Stasis:`) e `DeviceStateChanged` arriva solo per i device
  sottoscritti uno per uno **[scelta mia]**.
- **ARI non raggiungibile**: nessun evento nuovo; alla riconnessione il collettore chiude come
  `interrupted` le chiamate sparite (escono i loro `call.ended`) e lo stato degli interni si
  ricalcola (escono le differenze). L'istantanea iniziale dice `available: false` finché ARI non
  torna.

La catena diventa: `run_events` → postazioni → **diramazione** (`events::fan_out`) → registro
chiamate e, in parallelo, **inseguitore delle chiamate** degli eventi. Il registro riceve gli
eventi nello stesso ordine di oggi e non sa niente degli eventi; un errore o un panico negli eventi
non tocca il registro **[scelta mia]**.

## 8. Cosa c'è ora e cosa arriva con i pezzi 4, 5, 6, 9, 11

| Tipo | Ora (pezzo 3) | Dopo |
|---|---|---|
| `call.started`, `ringing`, `answered`, `ended` | tutte le chiamate (dialplan con `Dial()`) | pezzo 4: stessi eventi con le chiamate in Stasis; `data.call` invariato |
| `call.held`, `call.resumed` | quando Asterisk pubblica `ChannelHold`/`ChannelUnhold`: un telefono che mette in attesa con un re-INVITE `sendonly`/`inactive` | pezzo 4: attesa fatta dal server (bridge di attesa) per ogni chiamata; pezzo 5: attesa dall'API, con lo stesso evento |
| `call.transferred` | trasferimenti fatti dal telefono (REFER cieco e assistito) che il registro già riconosce | pezzo 5: trasferimenti dall'API, cieco e assistito, con lo stesso evento |
| `extension.state` | registrazione e attività dai canali dell'endpoint | pezzo 6: postazioni condivise, `dnd`, `presence.*` |
| consegna | WebSocket v1 | pezzo 9: webhook con la stessa busta e lo stesso catalogo; pezzo 11: Web CTI sullo stesso bus con la sessione |

Il contratto per i pezzi dopo: il bus (`events::EventBus`) e il catalogo non cambiano forma; un
pezzo che aggiunge un tipo lo aggiunge al catalogo con il suo permesso.

## 9. Filtro per tenant e permessi

### 9.1 Tenant

Ogni evento nasce con il suo tenant: per le chiamate quello che `to_record` ricava dai nomi dei
canali (`tenant_of` sugli slug di tutti i tenant), per gli interni lo slug dell'endpoint
(`endpoint_identifier`). Una connessione riceve solo gli eventi del tenant della sua credenziale.
Una chiamata senza tenant riconoscibile non produce eventi. `Yggdrasil-Tenant` come nel resto della
v1 (403 `tenant_mismatch` sull'apertura).

### 9.2 Due viste per evento

Le viste possibili di un evento sono solo due: con i numeri (`PersonalData: Lettura`) e senza.
L'evento si risolve una volta e si serializza **due volte** alla nascita (`full`, `masked`), con
la stessa `censor` dello storico (`numbers_visible` vero o falso, `mask_external_names` e Paese del
tenant); ogni connessione manda la vista del suo livello senza altre letture dal database
**[scelta mia]**. `extension.state` ha una vista sola (nessun numero esterno).

### 9.3 Permessi della connessione

- Alla sottoscrizione ogni tipo chiesto si confronta con il catalogo: quelli senza permesso finiscono
  in `denied` con il codice `forbidden`, gli altri in `subscribed`.
- La vista dei numeri è decisa da `PersonalData: Lettura` del chiamante (`V1Caller::permits`),
  ricalcolata a ogni rilettura della credenziale (§10.6).
- Sessione: livelli effettivi con breakglass, come la guardia della v1.

## 10. `GET /api/v1/events` (WebSocket)

### 10.1 Apertura e credenziale

`GET /api/v1/events` con `Upgrade: websocket`. La credenziale arriva in uno dei tre modi:

1. **Bearer nell'intestazione** (`Authorization: Bearer …`): per i programmi che possono mandare
   intestazioni. Vale l'ingresso della v1: token sbagliato 401 (e segnalazione al rilevamento),
   scaduto/revocato/sospeso 401 coi codici del pezzo 2, secchiello vuoto 429, `Yggdrasil-Tenant`
   diverso 403. L'apertura consuma un gettone del secchiello del token **[scelta mia]**.
2. **Sessione del pannello** (cookie), per il browser della stessa origine: stessa
   autenticazione della v1 e in più il **controllo d'origine anche se il metodo è `GET`**: con
   `crate::ui_auth::cross_site_headers` vero la risposta è 403 `forbidden` (contro il
   *cross-site WebSocket hijacking*: il browser allega il cookie anche a un WebSocket aperto da
   un'altra pagina) **[scelta mia]**.
3. **Primo messaggio** (né intestazione né cookie): l'apertura riesce, e il primo messaggio deve
   essere `{"type": "auth", "token": "yggt_…"}` entro **10 secondi**. Token valido: risposta
   `{"type": "authenticated", "credential": {...}}` (la stessa forma di `GET /api/v1/credential`,
   senza segreti). Token sbagliato: chiusura 4401 `unauthenticated` e segnalazione al rilevamento
   come un 401 HTTP; scaduto, revocato, applicazione sospesa: chiusura 4401 con il codice del
   pezzo 2; secchiello vuoto: 4429 `rate_limited`; nessun messaggio in tempo: 4408
   `auth_timeout`; qualunque altro messaggio prima di `auth`: 4401 `unauthenticated`.

Se c'è un'intestazione `Authorization` vale solo lei (come nel pezzo 2). Un token nella query
string (`?token=`, `?access_token=`) **non si legge mai**: la connessione resta senza credenziale.
Il messaggio `auth` è accettato una volta sola e solo senza un'altra credenziale.

Le connessioni senza credenziale in attesa del primo messaggio sono al più **256** in tutto il
processo; oltre, l'apertura riceve 503 `unavailable` **[scelta mia]**.

### 10.2 Messaggi del client

Testo JSON, al più 4 KiB per messaggio (oltre: chiusura 1009), al più 20 messaggi in 10 secondi
(oltre: 4429 `rate_limited`). Un messaggio illeggibile o di tipo sconosciuto: chiusura 4400
`invalid_message`.

| Messaggio | Effetto |
|---|---|
| `{"type": "auth", "token": "…"}` | §10.1, modo 3 |
| `{"type": "subscribe", "events": ["call.*", "extension.state"], "resume_after": "…"}` | sottoscrive (si aggiunge alle precedenti); `resume_after` facoltativo (§10.5) |
| `{"type": "unsubscribe", "events": ["extension.state"]}` | toglie i tipi |
| `{"type": "ping"}` | risposta `{"type": "pong"}` (il browser non manda i ping del protocollo) |

Nomi dei tipi: un tipo esatto del catalogo, una famiglia `call.*` o `extension.*`, oppure `*`
(tutti i tipi permessi). Un nome che non esiste: 4400 `invalid_message` (il motivo è solo il codice, §10.7).

### 10.3 Messaggi del server

| Messaggio | Quando |
|---|---|
| `{"type": "authenticated", "credential": {...}}` | dopo un `auth` riuscito |
| `{"type": "subscribed", "events": [...], "denied": [{"type": "...", "code": "forbidden"}], "resumed": true\|false}` | dopo ogni `subscribe` |
| `{"type": "snapshot", "available": bool, "calls": [...], "extensions": [...]}` | dopo un `subscribe` senza ripresa riuscita: chiamate aperte (`data.call` come in §6.3) e stati degli interni, solo per i tipi sottoscritti e con la vista dei numeri della connessione |
| `{"type": "event", "event": {busta}}` | ogni evento sottoscritto, in ordine di `id` |
| `{"type": "pong"}` | risposta a `ping` |

Un client non deve mai ricevere un evento il cui tipo non ha sottoscritto, né prima di
`subscribed`.

### 10.4 Heartbeat

Il server manda un ping del protocollo ogni **30 secondi**; se in **75 secondi** non arriva nessun
frame dal client (pong compreso), chiude con 4408 `heartbeat_timeout` **[scelta mia]**. Il
`ping` applicativo serve ai browser e a chi vuole misurare la latenza.

### 10.5 Ripresa dopo una disconnessione breve

- Il bus tiene per ogni tenant gli ultimi **1000** eventi e al più quelli degli ultimi **120
  secondi** **[scelta mia]**.
- Un client che si riconnette manda nel `subscribe` `resume_after` = l'`id` dell'ultimo evento
  ricevuto. Se quell'id è nella finestra del suo tenant, il server manda gli eventi successivi che
  la sottoscrizione e i permessi **di adesso** lasciano passare, poi quelli nuovi senza buchi né
  doppioni, e `subscribed.resumed` è `true`.
- Se l'id non c'è più (troppo vecchio, riavvio del server, id inventato o di un altro tenant):
  `resumed: false` e l'istantanea (`snapshot`); il client riparte da lì.
- La ripresa usa la vista dei numeri del livello di adesso (mai quella di chi aveva aperto la
  connessione prima).

### 10.6 Credenziale che cambia

- **Rilettura ogni 30 secondi**: token (`authenticate_token`, senza segnalazione al rilevamento) o
  sessione (`tenant_principal`); permessi e vista dei numeri si aggiornano; tipi non più permessi
  smettono di arrivare (nessun messaggio); credenziale non più valida → chiusura 4401 con il
  codice (`token_revoked`, `token_expired`, `application_disabled`, `unauthenticated`).
- **Subito** su revoca del token, sospensione, modifica dei permessi o cancellazione
  dell'applicazione: `services::applications` pubblica un avviso sul bus
  (`EventBus::credentials_changed`) e le connessioni del tenant rileggono la credenziale
  all'istante **[scelta mia]**. La sospensione del tenant (oggi solo durante il ripristino di un
  backup) vale alla rilettura successiva.
- **Scadenza** del token: chiusura 4401 `token_expired` all'istante di `expires_at`.
- La sessione che fa logout o scade si chiude alla rilettura successiva (al più 30 secondi).

### 10.7 Limiti e chiusure

- Al più **10** connessioni per credenziale (token o utente della sessione) e **200** per tenant:
  oltre, l'apertura riceve 429 `too_many_connections` (o, nel modo 3, chiusura 4429 dopo `auth`)
  **[scelta mia]**.
- **Client lento**: ogni connessione legge dal bus con una coda limitata (canale `broadcast` da
  4096 voci); se resta indietro oltre la coda, chiusura 4410 `lagged`. Il client può riprendere con
  `resume_after` (§10.5). Il server non accumula mai eventi per un client fermo **[scelta mia]**.
- **Spegnimento** del server: chiusura 1001 `shutting_down`.
- Errore interno: 1011 `internal`.
- Il motivo di chiusura è sempre e solo il codice in inglese: mai token, numeri o nomi.

| Codice | Motivi |
|---|---|
| 1001 | `shutting_down` |
| 1009 | messaggio troppo grande |
| 1011 | `internal` |
| 4400 | `invalid_message` |
| 4401 | `unauthenticated`, `token_expired`, `token_revoked`, `application_disabled` |
| 4408 | `auth_timeout`, `heartbeat_timeout` |
| 4410 | `lagged` |
| 4429 | `rate_limited`, `too_many_connections` |

### 10.8 Catalogo leggibile: `GET /api/v1/events/types`

Qualunque credenziale del tenant (`SelfRoute`, come `credential`): `{"items": [{"type",
"description", "module", "level", "allowed"}]}`, con `allowed` per la credenziale che chiama. È la
prima cosa che un integratore legge per sapere che cosa può sottoscrivere **[scelta mia]**.

### 10.9 OpenAPI

`GET /api/v1/events` ha il suo `#[utoipa::path]` con le risposte 101, 401, 403, 429, 503 e la
descrizione del protocollo; i messaggi (`ClientMessage`, `ServerMessage`, `EventEnvelope`,
`CallEventData`, `ExtensionStateData`) sono negli schemi dei componenti, così un client generato
ha i tipi. Il test d'inventario resta verde: `GET /api/v1/events` e `GET /api/v1/events/types`
sono `SelfRoute` con motivo «qualunque credenziale del tenant; i permessi valgono per tipo di
evento».

## 11. Componenti del server

### 11.1 Collettore (aggiunte, comportamento del registro invariato)

- `AriCallEvent::{ChannelHold(AriChannel), ChannelUnhold(AriChannel),
  EndpointStateChange(AriEndpoint)}` letti da `parse_call_event`; il `Collector` del registro e lo
  specchio delle postazioni li ignorano.
- `Collector::call_of_channel(&self, channel_id) -> Option<&str>` (chiave della chiamata aperta) e
  `Collector::peek(&self, key) -> Option<CompletedCall>` (istantanea non distruttiva: `finish` su
  una copia della chiamata aperta, `ended_ms` = ultimo evento visto). Servono `Clone` sulle
  strutture interne della chiamata aperta.
- Prova che nulla cambia: i test del collettore e di `cdr_writer` restano invariati e verdi.

### 11.2 Modulo `events`

`crates/yggdrasil-server/src/events/`:
- `catalog.rs`: tipi, permessi, descrizioni, corrispondenza dei nomi con `*`.
- `model.rs`: busta e dati (`EventEnvelope`, `CallEventData`, `CallEventView`, `ExtensionStateData`)
  con `Serialize` e `ToSchema`, riusando `PartyView` e `StepView`.
- `bus.rs`: `EventBus` (`Clone + Default`): `publish(TenantEvent)`, canale `broadcast`, finestra di
  ripresa per tenant, istantanea (chiamate aperte e stati degli interni per tenant), contatori
  delle connessioni, avvisi `credentials_changed`. Vive in `ServicesShared` (`state.services.
  events()`): nessun campo nuovo in `AppState` **[scelta mia]**.
- `calls.rs`: `CallTracker`, puro: tiene il suo `Collector`, applica ogni `CallEvent` e confronta
  `peek` prima e dopo per le chiamate toccate, producendo `CallSignal` (§6.2). Nessun I/O.
- `resolve.rs`: da `CallSignal` all'evento con le due viste (`to_record`, `censor`), con un tempo
  massimo di 2 secondi per evento (oltre: evento perso, `error!` senza numeri).
- `extensions.rs`: `ExtensionTracker`, puro: stato per interno da endpoint e canali (§6.4).
- `pipeline.rs`: i task che collegano ARI, inseguitori e bus (`run_call_events`,
  `run_extension_states`, `fan_out`), avviati in `lifecycle.rs`.
- `ws.rs`: l'handler WebSocket (§10) e la connessione.

### 11.3 Servizi

- `services::events` (nuovo, sottile): `types_for(caller) -> Vec<TypeInfo>` e le regole di
  sottoscrizione (tipo → permesso), usate da v1 e, nel pezzo 11, dalla Web CTI.
- `services::applications`: dopo revoca di un token, aggiornamento (permessi, sospensione) e
  cancellazione di un'applicazione chiama `EventBus::credentials_changed(slug)`.

## 12. Segreti e dati

- Il token del modo 3 si legge dal messaggio, si autentica e resta solo nella memoria del task
  della connessione (serve alla rilettura, §10.6); mai in log, `Debug`, motivi di chiusura,
  messaggi del server o eventi.
- Il log degli eventi ha solo id di canali, `linkedid`, slug e codici: mai numeri, nomi, token.
- Nessun dato nuovo nel database; nessuna voce d'audit per l'apertura o la chiusura delle
  connessioni (sono letture) **[scelta mia]**; i token sbagliati compaiono come oggi nella pagina
  «Sicurezza» con sorgente `api`.

## 13. Pannello e TUI

Nessuna vista nuova **[scelta mia]**. Non c'è nulla da gestire (gli eventi non hanno
configurazione: la sottoscrizione la fa il client), e una vista «eventi in diretta» duplicherebbe
la pagina «Chiamate» che già esiste. Il pannello usa le server function (decisione 3 della
scomposizione) e la sua prima pagina in tempo reale è la Web CTI del pezzo 11, sullo stesso bus.
La regola «tutto da API, pannello e TUI» vale per ciò che si configura: le sottoscrizioni webhook
del pezzo 9 avranno pannello e TUI.

## 14. Modello dati, migrazioni, backup

Niente: nessuna collezione, nessuna migrazione, nessun seed, nessuna voce del catalogo del backup.
Finestra di ripresa, istantanee e contatori stanno in memoria e si azzerano al riavvio.

## 15. Prova end-to-end: sezione f4c

Su debian-12 e alpine-3.22, dopo la `f4b`, chiedendo solo la `16c` (`[f4c]=16c` in
`e2e_select`). Client: uno script Python con la sola libreria standard (`/root/f4c-ws.py`, scritto
dalla sezione come gli altri aiutanti Python) che apre `ws://` o `wss://` (certificato non
verificato, come `curl -k`), manda l'intestazione, il cookie o il messaggio `auth`, sottoscrive,
risponde ai ping, scrive ogni messaggio ricevuto in un file JSONL e il codice di chiusura in un
file a parte; il token si legge da un file (modo 600) e non compare mai sulla riga di comando né
nell'output **[scelta mia]**: nessun pacchetto nuovo nelle immagini di prova (`curl` 7.88 di
debian non ha WebSocket, `websocat` non è in debian-12).

Casi:
1. **Preparazione**: applicazione `f4c-eventi` con `ActiveCalls: Elenco` e `Extensions: Elenco`
   (senza `PersonalData`), token; utente `f4c-privacy` con il ruolo del responsabile della
   privacy dato dalla piattaforma; interni 149 e 151 (telefoni SIPp sulle porte 5099 e 5100, da
   verificare liberi).
2. **Catalogo**: `GET /api/v1/events/types` col token: otto tipi, `allowed` vero per tutti; con
   un token senza `Extensions` `allowed` falso per `extension.state`.
3. **Primo messaggio**: client senza intestazioni, `auth` col token, `subscribe ["*"]` →
   `authenticated`, `subscribed` con otto tipi, `snapshot` con 149 `offline`.
4. **Registrazione**: il telefono di 149 si registra → `extension.state` 149 `registered: true`,
   `idle`.
5. **Chiamata dal provider** al DID di 149 dal numero esterno 0699887766, risposta dopo uno
   squillo: in ordine `call.started`, `call.ringing` (passo verso 149), `extension.state`
   `ringing`, `call.answered`, `extension.state` `busy`, `call.ended` (`outcome` `answered`),
   `extension.state` `idle`; il chiamante esterno mascherato in ogni evento; `call.ended`.`call.id`
   uguale all'`id` di `GET /api/v1/cdr/{id}` (stessi `caller`, `callee`, `outcome`, `talk_ms`).
6. **Numeri completi**: lo stesso flusso visto da un secondo client con il cookie di
   `f4c-privacy` (stessa origine): numero del chiamante completo. Cookie con `Origin` di un altro
   sito → 403.
7. **Trasferimento cieco**: 149 risponde e trasferisce a 151 (`uas-refer.xml`) →
   `call.transferred` con `transfer: "blind"`, `step.from` 149, `step.subject` 151, poi
   `call.answered` resta uno solo e `call.ended` alla fine.
8. **Attesa**: 149 risponde e mette in attesa con un re-INVITE `sendonly`, poi riprende con
   `sendrecv` (scenario SIPp nuovo `uas-hold.xml`) → `call.held` e `call.resumed` con `party`
   149.
9. **Isolamento**: durante il caso 5 una chiamata di beta (telefono beta-100 della 16c) non
   produce nessun evento per il client di acme; `Yggdrasil-Tenant: beta` col token di acme →
   403 `tenant_mismatch`; un token senza `ActiveCalls` che sottoscrive `call.*` → `denied` e nessun
   evento di chiamata.
10. **Ripresa**: il client si ferma dopo `call.started`, si riconnette con `resume_after` →
    `resumed: true` e gli eventi mancanti senza doppioni; con un id inventato → `resumed: false`
    e `snapshot`.
11. **Credenziale**: revoca del token mentre il client è connesso → chiusura 4401
    `token_revoked` entro 2 secondi; applicazione sospesa → 4401 `application_disabled`.
12. **Ingresso**: token nella query e nessun `auth` → chiusura 4401 al primo `subscribe`; nessun
    messaggio per 10 secondi → 4408 `auth_timeout`; token sbagliato nel primo messaggio → 4401 e
    un evento `api` nel rilevamento; `ping` → `pong`; il client vede almeno un ping del server in
    35 secondi.
13. **Riservatezza**: il valore del token non compare nel log del servizio né nei file del
    client; nessun numero esterno nel log del servizio dalle righe del modulo degli eventi.

## 16. Documenti

README (eventi in tempo reale: apertura, tre modi della credenziale, messaggi, catalogo, ripresa,
codici di chiusura, esempio con Python e con JavaScript del browser), packaging/README (sezione
`f4c`, client di prova, scenario `uas-hold.xml`), JOURNAL, STATE (prossima azione: pezzo 4),
roadmap (Fase 4: pezzo 3 chiuso). La scomposizione si tocca solo se l'esecuzione cambia qualcosa
del pezzo 3 (per esempio l'attesa spostata al pezzo 4, Ruling 9).

## 17. Lasciato a chi costruisce

Disposizione interna dei file di `events/`, strutture dati esatte del bus e della finestra,
testi delle descrizioni del catalogo, ordine dei campi, nomi dei test non elencati nel piano,
forma esatta dello script Python di prova.

## 18. Approcci considerati

### 18.1 Da dove nascono gli eventi delle chiamate

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | dal `watch` delle chiamate attive (differenze per canale) | nessuna modifica ad ARI né al registro | per canale, non per chiamata: niente `linkedid`, direzione, parti, trasferimenti; campi diversi dallo storico |
| B | macchina a stati nuova sugli eventi ARI | indipendente dal registro | rifà il raggruppamento per `linkedid`, i trasferimenti, il cellulare, le code: due logiche che divergono |
| **C** | un secondo `Collector` del registro, con `peek`, e la stessa `to_record`/`censor` | campi e censura dello storico per costruzione; l'`id` è quello del record | aggiunte al collettore (`Clone`, `peek`); una risoluzione con letture del DB per evento |

Scelta: **C**. Il secondo collettore (e non lo stesso del registro) isola il registro: nessuna
modifica al suo ciclo, un guasto negli eventi non perde record.

### 18.2 Da dove nasce lo stato degli interni

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | `DeviceStateChanged` dei device `PJSIP/…` | è lo stato dell'hint | l'ARI lo manda solo per i device sottoscritti uno per uno e non ne dà l'elenco iniziale; sottoscrivere ogni interno a ogni riconfigurazione |
| **B** | canali attivi dell'endpoint + `EndpointStateChange` + lettura degli endpoint | fonti già ricevute; stessa regola con cui Asterisk calcola il device | le postazioni condivise restano fuori (pezzo 6) |
| C | AMI `ExtensionStatus` | stato vero dell'hint | AMI spento per scelta (controllo 13 di `check-security`) |

Scelta: **B**.

### 18.3 Come arriva la credenziale sul WebSocket

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | solo il primo messaggio | un modo solo | i programmi che mandano intestazioni (la maggior parte) non usano l'ingresso della v1 già provato; il cookie del pannello inutilizzabile per la Web CTI |
| **B** | intestazione Bearer, cookie della stessa origine, o primo messaggio | ogni client usa quello che ha; stesso ingresso della v1 | tre strade da provare; controllo d'origine necessario per il cookie |
| C | token nella query | semplice per il browser | vietato dalle convenzioni (finisce nei log dei proxy) |

Scelta: **B**, nel rispetto della convenzione «nel primo messaggio o con la sessione, mai nella
query»: l'intestazione è in più, per chi non è un browser.

## 19. Scelte prese in autonomia

1. Ruling: eventi delle chiamate da un secondo `Collector` con `peek`, risolti con `to_record` e
   censurati con `censor` — «stessi campi e mascheramenti dello storico» vale per costruzione e
   l'`id` è quello del record — costo: `Clone` e `peek` nel collettore e 6-7 letture del DB per
   evento di chiamata (una cache per tenant è backlog se serve).
2. Ruling: il registro chiamate riceve gli eventi da una diramazione e non sa degli eventi — un
   guasto negli eventi non perde record — costo: il collettore lavora due volte (memoria e CPU
   modeste).
3. Ruling: stato degli interni dai canali dell'endpoint e da `EndpointStateChange`, non dagli
   hint letti da Asterisk — l'ARI non dà gli hint né l'elenco dei device PJSIP; la regola è quella
   con cui Asterisk calcola il device dell'hint — costo: un caso limite in cui il BLF dei telefoni
   e l'evento differiscono (postazioni, stati rari dei canali).
4. Ruling: postazioni condivise fuori dallo stato degli interni — le cita il pezzo 6 — costo:
   un utente seduto a una postazione appare libero sul suo interno finché non arriva il pezzo 6.
5. Ruling: nessun modulo RBAC nuovo; `call.*` chiede `ActiveCalls: Elenco`, `extension.state`
   `Extensions: Elenco` — sono i moduli che già proteggono gli stessi dati — costo: chi vuole dare
   gli eventi senza l'API delle chiamate attive non può separarli.
6. Ruling: `call.ended` con il riepilogo dello storico sotto `ActiveCalls: Elenco` e non
   `Cdr: Lettura` — è la fine di ciò che il client ha visto in diretta, con la stessa censura —
   costo: un'applicazione senza `Cdr` conosce esito e durata delle chiamate che ha osservato.
7. Ruling: credenziale con l'intestazione Bearer, con il cookie della stessa origine o nel primo
   messaggio, mai nella query — ogni client usa quello che ha, la convenzione è rispettata —
   costo: tre ingressi da provare.
8. Ruling: controllo d'origine sul WebSocket con il cookie anche se è un `GET` — il browser allega
   il cookie a un WebSocket aperto da un'altra pagina — costo: un client non browser con il cookie
   e un `Origin` sbagliato riceve 403.
9. Ruling: `call.held`/`call.resumed` da `ChannelHold`/`ChannelUnhold` già in questo pezzo, provati
   con un telefono SIPp che manda `sendonly` — l'attesa dal telefono esiste già oggi — costo: se
   Asterisk 22 non pubblicasse questi eventi per i canali fuori da Stasis, il caso 8 della f4c si
   toglie, i due tipi restano nel catalogo e la loro prova passa al pezzo 4 (scritto nella
   scomposizione e nel JOURNAL).
10. Ruling: `call.started` in più dei cinque momenti della scomposizione — una chiamata che va in
    IVR o in coda non squilla subito nessuno, e un integratore vuole aprire la scheda all'arrivo —
    costo: un tipo in più nel catalogo.
11. Ruling: `extension.state` con `status` (`busy` prima di `ringing`) e il campo `ringing` a parte
    — i quattro stati della scomposizione restano semplici e chi fa la risposta per assente vede lo
    squillo anche con l'interno occupato — costo: un campo in più da leggere.
12. Ruling: busta con `id` opaco `<boot>-<seq>`, `type`, `at`, `tenant`, `data`, la stessa per i
    webhook; sul WebSocket dentro `{"type": "event", "event": …}` — un solo modello per i pezzi 3
    e 9 — costo: un livello di annidamento in più sul WebSocket.
13. Ruling: finestra di ripresa di 1000 eventi e 120 secondi per tenant, in memoria — copre le
    riconnessioni brevi senza archivio — costo: dopo un riavvio del server o una disconnessione
    lunga il client riparte dall'istantanea.
14. Ruling: istantanea (`snapshot`) dopo ogni sottoscrizione senza ripresa riuscita, con chiamate
    aperte e stati degli interni — il client non deve combinare REST ed eventi per sapere da dove
    parte, e la Web CTI ne ha bisogno — costo: il bus tiene anche lo stato corrente per tenant.
15. Ruling: due viste serializzate alla nascita dell'evento (con e senza numeri) — le viste
    possibili sono solo due e nessuna connessione legge il DB per mandare un evento — costo: due
    serializzazioni per evento di chiamata.
16. Ruling: rilettura della credenziale ogni 30 secondi e subito sugli avvisi del servizio delle
    applicazioni — revoca immediata dove conta, sicurezza per il resto — costo: un cambio di ruoli,
    un logout della sessione o la sospensione del tenant valgono sul WebSocket dopo al più 30
    secondi.
17. Ruling: heartbeat con ping ogni 30 s e chiusura dopo 75 s di silenzio, più `ping`/`pong`
    applicativi — i proxy chiudono le connessioni ferme e il browser non manda ping del protocollo —
    costo: un client che non risponde ai ping viene chiuso.
18. Ruling: client lento chiuso con 4410 `lagged` invece di accumulare — memoria limitata; la
    ripresa recupera — costo: un client molto lento si riconnette spesso.
19. Ruling: 10 connessioni per credenziale, 200 per tenant, 256 in attesa del primo messaggio,
    10 s per autenticarsi — limitano le risorse senza toccare l'uso normale — costo: un'integrazione
    con molte istanze sullo stesso token deve usare più token.
20. Ruling: il bus in `ServicesShared` e non in un campo nuovo di `AppState` — `AppState` si
    costruisce a mano in 87 file di test, `ServicesShared` ha `Default` e va già sia all'HTTP sia a
    `run_with_asterisk` — costo: il bus sta accanto ai servizi di chiamata.
21. Ruling: `GET /api/v1/events/types` per ogni credenziale — l'integratore sa cosa può
    sottoscrivere prima di aprire il WebSocket — costo: una rotta in più.
22. Ruling: nessuna vista nel pannello né nella TUI — non c'è niente da configurare e la pagina
    «Chiamate» esiste già; la prima vista in tempo reale è la Web CTI del pezzo 11 — costo: chi
    vuole guardare gli eventi senza programmare usa lo script di prova o il browser.
23. Ruling: nessuna voce d'audit per le connessioni — sono letture, come `GET` — costo: chi vuole
    sapere chi ascoltava ha solo il log del servizio (id del token, mai il valore).
24. Ruling: client di prova in Python con la sola libreria standard — `python3` è già nelle due
    immagini, `curl` di debian-12 non ha WebSocket e `websocat` non è in debian-12 — costo: circa
    120 righe di script di prova da mantenere.
