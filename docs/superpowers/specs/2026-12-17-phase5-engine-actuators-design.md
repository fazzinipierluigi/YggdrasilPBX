# Motore dei passi e attuatori (Fase 5, pezzo 2) — spec

Data: 2026-12-17. Scomposizione: `docs/superpowers/specs/2026-12-16-phase5-decomposition.md`,
«Pezzo 2 — Motore dei passi e attuatori», «Regole comuni» e «Lasciato alle spec dei pezzi».
Pezzo 1: `2026-12-16-phase5-vault-design.md` (interfaccia `resolve`, `SecretReferences`).
Precedenti di Stasis: ADR-0005 e ADR-0006 (`docs/progress/DECISIONS.md`), servizi di chiamata
(`call_services/`). Rete in uscita: spec dei webhook della Fase 4 (§11, `webhooks/net.rs`).
Convenzioni della v1, del pannello e della TUI: Fase 4, riprese senza ripeterle dove non cambiano.

Parte da `develop` dopo il commit di questa spec e del suo piano; branch `feat/phase5-actuators`.
Crate `yggdrasil-heimdall` (oggi vuoto). **ADR-0007** nuova (§7). Migrazioni: `TELEPHONY_MIGRATIONS`
versione **21** (attuatori) e `HEIMDALL_MIGRATIONS` versione **1** (registro), in coda a
`TENANT_MIGRATIONS` (5 elementi); seed delle ACL **16**; un modulo RBAC nuovo (`Actuators`, 26
moduli); nessun controllo di `check-security` nuovo. Sezione di prova nuova **f5b**. Conteggio:
**7 rotte v1** del tenant, nessuna rotta della piattaforma; ~11 task, il primo è la prova su
Asterisk reale dei comportamenti del §7.4. Il pezzo non si divide: motore senza attuatori non si
prova end-to-end.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta nostra]** e raccolte in fondo (§24) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

L'attuatore è il primo uso del motore dei passi: «un interno 600 che, quando chiamato, apre un
cancello tramite una chiamata API». Il motore è condiviso con l'instradamento dinamico (pezzo 3) e
con lo script (pezzi 4-6): il suo modello dei passi, le variabili, i limiti, il modo di stare in
Stasis e il registro delle esecuzioni si decidono qui una volta. Gli attuatori sono il dominio che
li mette alla prova con una chiamata vera.

## 2. Obiettivi

1. Un modello dei passi unico (JSON della v1 = forma dell'editor del pannello = forma della TUI)
   con il repertorio della scomposizione meno lo Script (pezzo 4).
2. Validazione completa al salvataggio: ogni errore con il percorso del passo, tutti insieme.
3. Esecuzione dentro un'applicazione Stasis del server con due orologi (passo esterno e
   sequenza) e nessuna chiamata che resta appesa, nemmeno con il server fermo.
4. Attuatori: numero nel piano degli interni, nome, passi; chiamabili dagli interni e come
   destinazione.
5. Segreti dal portafoglio per id, mai in chiaro fuori dalla richiesta in uscita.
6. Registro delle esecuzioni per tenant, breve, visibile dall'attuatore.
7. v1, pannello, TUI, audit; prova end-to-end del cancello con un server HTTP di prova.

## 3. Non obiettivi (questo pezzo)

- Instradamento dinamico, `DestinationKind::DynamicRoute`, modulo `DynamicRoutes` (pezzo 3): qui
  solo le interfacce (§20).
- Passo Script, `muspell`, permessi degli script (pezzi 4-6).
- Prova di un attuatore senza chiamata («esegui adesso» dal pannello) **[scelta nostra]**
  (Ruling 27): un passo HTTP vero aprirebbe il cancello; backlog della Fase 11.
- Code come luogo di esecuzione (Fase 7). Editor a grafo (escluso dalla scomposizione).

## 4. Anti-obiettivi

- Un canale fermo in Stasis senza audio oltre i limiti: per un CRM lento, per un server fermo, per
  un evento perso.
- Il valore di un segreto in una variabile, in un log, nell'audit, nel registro, in un errore, in
  un `Debug`.
- Un modello di variabile che inietta intestazioni (CR/LF), cambia l'host dell'URL o rompe il
  JSON del corpo.
- Un attuatore e un instradamento dinamico fusi in un'unica entità (§0.1): qui nasce solo il
  primo, con collezione, pagina, modulo e sezione v1 propri.
- Un'esecuzione che non termina: niente salti né cicli nei passi.

## 5. Stato attuale

- `crates/yggdrasil-heimdall`: vuoto, senza dipendenze.
- Stasis: tre applicazioni (`yggdrasil-calls`, `yggdrasil-services`, `yggdrasil-record`) con
  dispatcher, sessioni (`calls_common::SessionRegistry`), riconciliazione alla riconnessione,
  ripiego con `STASISSTATUS=FAILED` e `TIMEOUT(absolute)` (ADR-0005).
- Destinazioni: `Destination`/`DestinationKind`/`Greeting` in `yggdrasil-telephony`
  (`route.rs`, `voicemail.rs`), resi nel dialplan da `destination_goto` e `AppTargets::steps`
  (classi, priorità delle code, esistenza). Spazio dei numeri interni: `references::number_taken`;
  grafo dei riferimenti e dei giri: `references::uses`, `reject_cycle`.
- UI (WASM) e TUI dipendono solo da `yggdrasil-wire` (crate foglia solo serde).
- Rete in uscita: `webhooks/net.rs` (classi degli indirizzi, reti interne aperte dalla piattaforma
  in `platform_config` `webhooks`, risolutore senza rebinding, `origin()` per i log).
- Portafoglio: `Vault::resolve`, `SecretReferences` con `NoReferences`,
  `ServiceError::SecretInUse { message }` (testo da strutturare: JOURNAL 2026-12-17).
- Seed ACL fino a 15, `TELEPHONY_MIGRATIONS` fino a 20, controlli di sicurezza fino al 18, prove
  end-to-end fino a f5a.

## 6. Dove sta il codice

**[scelta nostra]** (Ruling 1 e 2):

| Crate | Contenuto |
|---|---|
| `yggdrasil-wire` | `flow`: tipi dei passi (serde, OpenAPI con la feature `openapi`), `Step::walk` per visitare l'albero. `destination`: `Destination`, `DestinationKind`, `Greeting` **spostati** qui da telephony, che li riesporta dagli stessi percorsi. |
| `yggdrasil-heimdall` | validazione dei passi, modelli di variabile, condizioni, limiti, motore (`run`) astratto su porte (`CallPort`, `HttpPort`, `SecretPort`, orologio), modello e scrittura del registro, `HEIMDALL_MIGRATIONS`. Dipende da `wire`, `vault` (tipo `SecretValue`), `mongodb`, `regex`, `serde_json`, `jiff`, `tokio`. **Non** dipende da telephony né da ARI. |
| `yggdrasil-telephony` | `actuator.rs` come `ivr.rs`: collezione `actuators`, CRUD, numero nello spazio interno, riferimenti, dialplan. Dipende da heimdall per la validazione dei passi. |
| `yggdrasil-server` | `flows/`: applicazione Stasis `yggdrasil-heimdall` (dispatcher, sessioni, riconciliazione, adattatori ARI, HTTP su `webhooks::net`, vault, limite di concorrenza); `services/actuators.rs`; `api_v1/actuators.rs`; `ui_actuators.rs`; `tui_channel/actuators.rs`; implementazione di `SecretReferences`. |
| `yggdrasil-ui`, `yggdrasil-tui` | pagine e schermate (§18, §19). |

Lo spostamento di `Destination` non cambia JSON né OpenAPI (i test di inventario e un confronto
dello schema lo fissano). `Destination::target` (che restituisce un `Ref` di telephony) diventa la
funzione `references::target_of(&Destination)`.

## 7. ADR-0007 — Sequenze di passi in Stasis

Testo da aggiungere a `docs/progress/DECISIONS.md` nel primo task del piano.

### 7.1 Contesto

La Fase 5 esegue sequenze di passi (HTTP, condizioni, audio, cifre, destinazioni) su una chiamata
viva: attuatori (pezzo 2) e instradamento dinamico (pezzo 3). Il dialplan non può farlo in modo
sicuro: `CURL()` non ha protezione SSRF né mascheramento dei segreti né tempi affidabili. ADR-0005
ha già il modello: il server prende il canale in Stasis, il dialplan resta responsabile di
instradamento e destinazioni, e un ripiego dichiarato copre il server assente.

### 7.2 Decisione

- **Applicazione** nuova **`yggdrasil-heimdall`** **[scelta nostra]** (Ruling 3), con dispatcher,
  sessioni e riconciliazione proprie, nello stile di `call_services`. Argomenti di `Stasis()`
  scritti solo dal dialplan generato, mai da dati del chiamante: `actuator,{slug},{id}` (pezzo 3:
  `route,{slug},{id}`). Il tenant viene solo da qui.
- **Ingresso**: ogni attuatore ha un context `tenant-{slug}-act_{numero}` (nome lungo con
  `context_name`). L'exten `s` conta il salto (`hop_guard`, come IVR e ring group), azzera
  `YGG_FLOW_HANDLED`, scrive `TIMEOUT(absolute)=3` ed entra in Stasis. L'exten del numero nel
  context interno (`tenant-{slug}-sys_internal`) e ogni destinazione `actuator` fanno
  `Goto(tenant-{slug}-act_{numero},s,1)`.
- **Presa del canale**: la prima azione del server **sul canale** è sostituire il
  `TIMEOUT(absolute)` con una **rete di sicurezza** pari al limite complessivo della sequenza più
  15 s **[scelta nostra]** (Ruling 5); poi manda `ring` (indicazione di squillo) se il canale non
  ha risposto. Prima vengono le letture dell'ammissione (§27): `CONTEXT` del canale via ARI,
  tenant e attuatore da MongoDB, controllo che il canale stia nel context del suo attuatore,
  attuatore acceso, permesso di concorrenza. Tutto entro i 3 s di `s` (un `warn` oltre 2 s); se
  nel frattempo il canale è caduto (per esempio `T` scattato dopo un MongoDB lento), la sessione
  esce senza toccarlo e senza documento.
- **Risposta pigra** **[scelta nostra]** (Ruling 15): il server risponde (`answer`) solo al primo
  passo che usa l'audio (Riproduci, Leggi cifre); una sequenza di soli HTTP e destinazioni non
  risponde mai (nessun addebito per chi chiama da un trunk, la destinazione squilla normalmente).
- **Ritorno al dialplan per «Vai a destinazione»** **[scelta nostra]** (Ruling 4): il context
  dell'attuatore ha un exten per ogni destinazione distinta che compare nei suoi passi, di nome
  `g` + i primi 12 caratteri esadecimali dello SHA-256 della destinazione serializzata (tipo,
  numero, priorità, saluto). Ogni exten azzera `TIMEOUT(absolute)` e contiene i passi di
  `AppTargets::steps` (classe esterna, priorità della coda, controllo di esistenza): il dialplan
  resta l'unico a sapere come si raggiunge una destinazione. Il server controlla che l'exten
  esista (`DIALPLAN_EXISTS({context},g…,1)` via ARI), scrive `YGG_FLOW_HANDLED=1`, azzera
  `TIMEOUT(absolute)` e fa `continue` verso `(tenant-{slug}-act_{numero}, g…, 1)`. Il nome
  dipende dal contenuto: una modifica dei passi durante una chiamata non manda la chiamata in
  corso altrove; se la destinazione è sparita vale l'errore (`failed`, codice `call`, sul
  percorso del passo `goto`), e l'exten `i` del context copre la modifica fra il controllo e il
  `continue` (correzione del Task 1: ARI accetta un `continue` verso un exten assente).
- **Fine, riaggancio**: il server chiude il canale.
- **Errore, limite, rifiuto**: il server fa `continue` verso l'exten **`err`** del context, che
  azzera `TIMEOUT(absolute)`, riproduce l'audio d'errore dell'attuatore (§13.1, `ss-noservice` se
  non scelto) e riaggancia.

### 7.3 Ripiego se il server non risponde

- Applicazione non connessa (`STASISSTATUS=FAILED`, immediato): la priorità dopo `Stasis()` va a
  `err`.
- Server connesso ma fermo: dopo 3 s l'exten `T` va a `err`.
- Server che lascia il canale senza `continue` né riaggancio (`YGG_FLOW_HANDLED` vuoto dopo
  `Stasis()`): `err`.
- Server che cade a metà sequenza: la rete di sicurezza (`T` dopo limite + 15 s) porta a `err`;
  alla riconnessione la riconciliazione manda a `err` ogni canale dell'applicazione senza
  sessione e segna `interrupted` le esecuzioni rimaste `running` (§14).
- Nessun rifiuto: un attuatore che non risponde dice «servizio non disponibile» e chiude.

### 7.4 Comportamenti di Asterisk 22.11 da provare prima del codice (Task 1)

1. `TIMEOUT(absolute)` riscritto dal server via ARI mentre il canale è in Stasis, e `T` eseguito
   allo scadere della rete di sicurezza (ADR-0005 lo prova solo per 3 s).
2. `POST /channels/{id}/ring` su un canale non risposto: il telefono sente lo squillo; un trunk
   riceve 180.
3. `continue` verso un exten `g…` che fa `Gosub(sys_dial…)`: la chiamata entra in
   `yggdrasil-calls` e resta controllabile (ADR-0005).
4. `ChannelDtmfReceived` durante una riproduzione e durante l'attesa.
5. Canale `;2` di una gamba di consultazione (trasferimento cieco dall'API verso il 600) in
   Stasis: audio e riaggancio arrivano al trasferito.
Ripiego deciso per ogni voce: (1) senza `T` in Stasis, la rete di sicurezza è un timer del
server e resta la riconciliazione; (2) senza `ring`, `Progress()` nel dialplan prima di
`Stasis()` (nessun tono, nessun addebito); (3) nessun ripiego necessario (è il comportamento di
ogni destinazione); (4) le cifre arrivate durante l'audio fermano l'audio se il passo lo chiede,
altrimenti si scartano; (5) il caso diventa un limite dichiarato nella documentazione.

### 7.5 Conseguenze

- Un WebSocket ARI in più (`app=yggdrasil-heimdall`); un context per attuatore.
- Il server tiene in memoria le esecuzioni in corso (sessioni, contatori di concorrenza): un
  riavvio le interrompe (riconciliazione, §7.3).
- Le destinazioni di una sequenza sono note al salvataggio: lo script del pezzo 4 sceglie fra
  destinazioni dichiarate nel passo, mai una qualunque (§20).

### 7.6 Scartate

- Passi compilati nel dialplan (`CURL()`, `GotoIf`): niente SSRF, segreti in chiaro nel
  dialplan e nei log di Asterisk, tempi non controllabili.
- Riuso di `yggdrasil-services` con un ramo in più: la sua riconciliazione (parcheggio, paging,
  conferenze) ha regole diverse; un errore in un dominio non deve toccare l'altro.
- `continue` diretto verso il context della destinazione calcolato dal server: duplica nel server
  la logica di `AppTargets::steps` (classi, priorità, esistenza).
- AGI/FastAGI: un secondo protocollo da esporre, senza gli eventi di ARI.

## 8. Modello dei passi

### 8.1 Forma JSON (v1, pannello, TUI)

```json
[
  { "type": "http", "method": "POST",
    "url": "https://cancello.example/api/apri?varco={{varco}}",
    "headers": [{ "name": "X-Chiamante", "value": "{{caller.number}}" }],
    "auth": { "secret_id": "6760…", "mode": "bearer" },
    "body": { "kind": "json", "template": "{\"da\": \"{{caller.number}}\"}" },
    "timeout_s": 5, "any_status": false, "status_var": "codice_http",
    "extract": [{ "var": "stato", "pointer": "/status" }],
    "on_error": [{ "type": "play", "sound": "cancello-guasto" }, { "type": "hangup" }] },
  { "type": "if", "match": "all",
    "conditions": [{ "var": "stato", "op": "eq", "value": "open" }],
    "then": [{ "type": "play", "sound": "cancello-aperto" }],
    "else": [{ "type": "goto", "destination": { "kind": "extension", "number": "201" } }] },
  { "type": "set", "var": "nota", "value": "{{caller.name}} alle {{now.time}}" },
  { "type": "wait", "seconds": 2 },
  { "type": "read_digits", "var": "codice", "prompt": "chiedi-codice",
    "max_digits": 6, "timeout_s": 10, "terminator": "#" },
  { "type": "hangup" }
]
```

Tipo `Step` in `yggdrasil-wire::flow`, `#[serde(tag = "type", rename_all = "snake_case",
deny_unknown_fields)]`; il pezzo 4 aggiunge `script`. Un campo sconosciuto o un tipo sconosciuto
è 422.

### 8.2 Repertorio e semantica

| Tipo | Campi | Semantica |
|---|---|---|
| `http` | `method` (`GET`, `HEAD`, `POST`, `PUT`, `PATCH`, `DELETE`), `url`, `headers`, `auth`, `body`, `timeout_s`, `any_status`, `status_var`, `extract`, `on_error` | Una richiesta (§12). Successo: risposta 2xx, oppure qualunque risposta con `any_status`. Poi `status_var` (se dato) riceve il codice e ogni `extract` riceve il valore del JSON Pointer. |
| `if` | `match` (`all`\|`any`), `conditions` (1-10), `then`, `else` | Valuta le condizioni (§10) ed esegue un ramo; poi prosegue col passo successivo all'`if`. Rami vuoti ammessi. |
| `set` | `var`, `value` (modello) | Assegna. |
| `wait` | `seconds` (1-60) | Attesa; il chiamante sente lo squillo se il canale non ha risposto, silenzio se ha risposto. |
| `play` | `sound` (nome nella libreria del tenant) | Risponde se serve e riproduce fino in fondo. |
| `read_digits` | `var`, `prompt` (audio facoltativo), `max_digits` (1-32), `timeout_s` (1-60), `terminator` (`#`, `*` o nessuno) | Risponde se serve; il prompt si interrompe alla prima cifra; si ferma a `max_digits`, al terminatore (escluso dal valore) o al tempo; `timeout_s` è l'attesa **per ogni cifra**, non per l'insieme. Nessuna cifra: variabile vuota, non è un errore. |
| `goto` | `destination` (`Destination`) | Termina: ritorno al dialplan (§7.2). |
| `hangup` | — | Termina: riaggancio. |

Audio e destinazioni sono **statici** (niente modelli) **[scelta nostra]** (Ruling 25): si
controllano al salvataggio, bloccano la cancellazione di ciò che citano e permettono gli exten
`g…`. Una scelta dinamica si scrive con un `if`.

### 8.3 Fine di una sequenza

- Attuatore: arrivare in fondo (anche dopo un ramo) equivale a `hangup` (scomposizione).
- Il motore riceve la **modalità** (`Mode::Actuator`; `Mode::DynamicRoute` dal pezzo 3, dove
  arrivare in fondo significa ripiego). La regola del pezzo 3 «ogni ramo finisce con `goto`»
  è una sua validazione.

### 8.4 Errori dei passi

- Codici di errore di un passo: `timeout`, `network`, `blocked` (indirizzo non ammesso),
  `insecure` (HTTP in chiaro fuori dalle reti interne aperte), `tls`, `status` (non 2xx senza
  `any_status`), `too_large`, `invalid_json` (solo se ci sono `extract`), `secret_unavailable`
  (segreto cancellato, non decifrabile, chiave assente), `sound_missing`, `call` (errore ARI).
- **Ramo `on_error`** sul solo passo `http` **[scelta nostra]** (Ruling 9) (dal pezzo 4 anche su
  `script`): se presente, l'errore lo esegue e poi la sequenza prosegue dopo il passo; la
  variabile `error.code` contiene il codice. Se assente, l'errore **chiude la sequenza**: esito
  `failed`, `err` per l'attuatore, ripiego per l'instradamento (pezzo 3).
- Un errore dentro `on_error` chiude la sequenza (nessun annidamento di gestori).
- `play` con audio sparito, `call`: chiudono la sequenza (non hanno `on_error`).

## 9. Variabili e modelli

### 9.1 Variabili

Predefinite (in sola lettura; i nomi col punto non sono assegnabili) **[scelta nostra]**
(Ruling 24):

| Nome | Valore |
|---|---|
| `caller.number` | numero di chi chiama (`CALLERID(num)`) |
| `caller.name` | nome dalla rubrica (`contacts::lookup::lookup_name`), altrimenti `CALLERID(name)`, altrimenti vuoto |
| `caller.extension` | interno del tenant se chi chiama è un interno, altrimenti vuoto |
| `call.dialed` | numero composto (`CALLERID(dnid)`: il DID per un trunk, il numero per un interno) |
| `call.id` | `uniqueid` del canale |
| `flow.kind`, `flow.name`, `flow.number` | `actuator`, nome e numero dell'attuatore |
| `tenant.slug` | slug |
| `now.date`, `now.time`, `now.weekday`, `now.iso` | `AAAA-MM-GG`, `HH:MM`, `1`-`7` (lunedì = 1), RFC 3339; nel fuso del tenant (`tenant_settings.timezone`) all'inizio dell'esecuzione |
| `error.code` | codice dell'ultimo errore gestito (§8.4), vuoto altrimenti |

Dell'utente: nome `[a-z][a-z0-9_]{0,31}`, assegnate da `set`, `read_digits`, `status_var`,
`extract`. Al più **64** nomi distinti per sequenza; valori testo, al più **4 KiB** (oltre si
tronca e il registro lo annota). Non assegnata: vuota.

### 9.2 Modelli

Sintassi propria `{{nome}}` (spazi interni ammessi), senza espressioni, filtri né cicli **[scelta
nostra]** (Ruling 6); `{{` letterale non è previsto. Il nome citato deve essere predefinito o
assegnato da qualche passo della sequenza, altrimenti 422 al salvataggio. **Escaping automatico
per campo**:

| Campo | Trattamento del valore |
|---|---|
| `url` | percent-encoding di tutto tranne i caratteri non riservati; ammesso **solo dopo l'host** (percorso, query): schema, host e porta sono statici **[scelta nostra]** (Ruling 7) |
| `headers[].value` | caratteri di controllo tolti (niente CR/LF); nomi delle intestazioni statici |
| `body` `json` | escaping di stringa JSON (senza virgolette: le scrive l'amministratore); al salvataggio il modello con ogni variabile sostituita da `x` deve essere JSON valido |
| `body` `form` | coppie `name`/`value` con codifica `application/x-www-form-urlencoded` |
| `body` `text` | nessuno; `content_type` statico (`text/plain`, `application/xml`, …) |
| `set.value`, `conditions[].value` | nessuno |

## 10. Condizioni

- `var`: nome di variabile (predefinita o dell'utente). `value`: modello (§9.2).
- Operatori **[scelta nostra]** (Ruling 8): `eq`, `ne`, `contains`, `gt`, `ge`, `lt`, `le`,
  `exists` (non vuota; `value` assente), `regex`. Maiuscole distinte ovunque (per ignorarle,
  `(?i)` nella regex).
- `gt`/`ge`/`lt`/`le` solo numerici (decimali con punto, `i64`/`f64`): se uno dei due lati non è
  un numero la condizione è falsa e il registro lo annota.
- `regex`: crate `regex` (tempo lineare, niente lookaround), espressione statica (non modello) di
  al più 256 caratteri, compilata al salvataggio con `size_limit` di 64 KiB; vera se trova una
  corrispondenza.
- `match: all` = tutte vere, `any` = almeno una.

## 11. Limiti e tempi

| Limite | Valore |
|---|---|
| Passi per sequenza (rami compresi) | 100 |
| Profondità dei rami (`if`, `on_error`) | 5 |
| Condizioni per `if` | 10 |
| Intestazioni per passo HTTP; URL; corpo | 20; 2048 caratteri; 16 KiB |
| Risposta HTTP letta | 256 KiB (oltre: `too_large`) |
| Tempo di un passo esterno (`timeout_s`) | predefinito 5 s, 1-30 s |
| Tempo complessivo (`limits.total_s`) | predefinito 120 s, 10-900 s |
| Esecuzioni contemporanee | 20 per tenant, 200 per la piattaforma |
| Attuatori per tenant | 200 |

Valori nel codice di heimdall **[scelta nostra]** (Ruling 12), come costanti documentate.

- Il motore tiene i **due orologi** della scomposizione: il tempo del passo (HTTP; dal pezzo 4
  Script) e il tempo complessivo (comprende audio, cifre, attese). Allo scadere del complessivo il
  passo in corso si annulla (audio fermato, richiesta abbandonata), esito `timed_out`, `err`.
- Riaggancio del chiamante: la sequenza si ferma subito, il passo in corso si annulla, esito
  `caller_hangup`. Una richiesta già partita non si richiama indietro.
- Oltre il limite di concorrenza **[scelta nostra]** (Ruling 13): esito `rejected` senza eseguire
  nulla, `err`. Il contatore si rilascia con un guard anche su panic del task.

## 12. Rete in uscita e segreti

- Il passo HTTP usa il client per tenant di `webhooks::net` (risolutore che controlla tutti gli
  indirizzi, niente rebinding, radici TLS di sistema) e la stessa lista di **reti interne aperte**
  dalla piattaforma (`/api/v1/platform/webhook-networks`) **[scelta nostra]** (Ruling 20): HTTPS
  verso indirizzi pubblici e verso reti aperte; HTTP in chiaro solo se tutti gli indirizzi stanno
  in una rete aperta per il tenant (`insecure` altrimenti); mai indirizzi vietati (`blocked`).
  Al salvataggio: schema `http`/`https`, niente credenziali nell'URL, un host IP letterale vietato
  è 422.
- **Redirect mai seguiti** **[scelta nostra]** (Ruling 10): una 3xx è una risposta come le altre
  (fallisce senza `any_status`).
- **Autenticazione** (`auth`, facoltativa): `secret_id` e `mode`:
  `bearer` (`Authorization: Bearer …`), `basic` (segreto `basic`: utente e password),
  `header` con `header_name` (valore grezzo), `query` con `param` (parametro dell'URL).
  Compatibilità al salvataggio: `basic` solo con segreti `basic`; gli altri solo con `token`;
  `database` mai (422). Il segreto deve esistere (422 `field` nel percorso del passo).
- Il valore si ottiene con `Vault::resolve` **al momento del passo**, resta in `Zeroizing` e
  finisce solo nella richiesta. Non entra in nessuna variabile. Un'intestazione dei `headers`
  con lo stesso nome di quella dell'`auth` è 422.
- Log e registro: dell'URL solo `origin()` nei log; nel registro l'URL **sempre** senza query né
  frammento, qualunque sia il `mode` (§27: più sicuro del `?…` del solo modo `query`).
- **Rischio accettato e sua difesa** (revisione finale, 2026-12-17): un attuatore manda il valore
  di un segreto a un host remoto, per costruzione. Chi scrive un passo `http` con `auth` sceglie
  anche l'host: con un host suo leggerebbe il valore. Per questo scrivere o cambiare un `auth`
  richiede `Vault: Scrittura` (§15), cioè chi gestisce già i valori del portafoglio. La difesa
  vera, il segreto legato alle origini ammesse (lista di host decisa da chi ha `Vault:
  Scrittura`), è nel backlog del pezzo 4 («HTTP mediato dal server, controllo per host,
  segreti»).

## 13. Attuatori

### 13.1 Risorsa

| Campo | Tipo | Note |
|---|---|---|
| `id` | ObjectId | |
| `number` | stringa | numero interno, stesse regole dei numeri di IVR e ring group; **non modificabile** **[scelta nostra]** (Ruling 18) |
| `name` | stringa 1-64 | unico nel tenant senza distinzione di maiuscole |
| `description` | stringa 0-500 | |
| `enabled` | bool | spento: il numero e le destinazioni vanno subito a `err`, senza Stasis **[scelta nostra]** (Ruling 17) |
| `allowed_extensions` | lista di interni | vuota = ogni interno; vale solo per la chiamata diretta al numero **[scelta nostra]** (Ruling 19) |
| `external_class` | classe o `null` | obbligatoria se un `goto` porta a `external` (come IVR) |
| `error_sound` | audio o `null` | audio di `err`; `null` = `ss-noservice` |
| `limits.total_s` | intero | §11 |
| `steps` | lista di `Step` | 1-100 passi |
| `created_at`, `updated_at` | RFC 3339 | |
| `problems` | lista | solo nel dettaglio: segreti mancanti o non decifrabili citati dai passi (testo senza valori) |

### 13.2 Numerazione e chiamata

- `number_taken` riconosce gli attuatori (`Ref::Actuator(numero)`): un attuatore non prende un
  numero di interno, coda, IVR, ring group, paging, sala, lotto o slot, e viceversa (409
  `conflict`, come oggi).
- Context interno: exten del numero. Se `allowed_extensions` non è vuota, controlla l'interno di
  chi chiama (`YGG_AGENT` di `caller_steps`) e manda gli altri a `err`.
- **`DestinationKind::Actuator`** (`number` = numero dell'attuatore), offerta in ogni selettore
  generico di destinazione (rotte in entrata e regole, IVR, ring group, code, follow-me, filtro
  segretaria, lotti di parcheggio) **[scelta nostra]** (Ruling 26). Un attuatore spento resta
  sceglibile.
- **Riferimenti** (`references::uses`, calcolati visitando i passi con `Step::walk`): un
  attuatore cita gli audio (`play`, `read_digits.prompt`, `error_sound`), le destinazioni dei
  `goto`, la classe esterna, gli interni di `allowed_extensions` (non bloccanti, come i membri di
  un ring group). Chi cita un attuatore (rotte, IVR, …) ne blocca la cancellazione (409
  `in_use`).
- **Giri**: l'attuatore è un nodo del percorso; tutte le destinazioni dei suoi `goto` sono passi
  automatici (qualunque ramo) **[scelta nostra]** (Ruling 26). `reject_cycle` rifiuta attuatore
  600 → ring group → nessuna risposta → 600. A tempo di chiamata resta `hop_guard`.

### 13.3 Riferimenti ai segreti

- Il server implementa `SecretReferences` leggendo gli attuatori del tenant e visitando i passi:
  `Reference { kind: "actuator", id, name: "<numero> <nome>" }`. Il pezzo 3 aggiunge gli
  instradamenti.
- `ServiceError::SecretInUse { references: Vec<Reference> }` sostituisce `{ message }`: la v1
  risponde 409 `in_use` con `users` (`["actuator 600 Cancello"]`) e il messaggio di oggi;
  pannello e TUI leggono l'elenco, non il testo.

## 14. Registro delle esecuzioni

Collezione del tenant **`flow_runs`**, comune ai due domini con `flow.kind` **[scelta nostra]**
(Ruling 14), scritta da heimdall:

```
{ _id, flow: { kind: "actuator", id, number, name },
  call_id, caller_number, dialed,
  started_at, ended_at, duration_ms,
  outcome: running | completed | hangup | goto | caller_hangup | failed | timed_out
         | rejected | interrupted,
  destination,            // solo goto
  error: { code, step },  // solo failed
  steps: [ { path: "2.then.0", type, started_ms, duration_ms,
             result: ok | error | handled_error | cancelled,
             error, http: { method, url, status, bytes, request_body, response_body },
             branch: then | else, condition_results: [bool],
             vars: [{ name, value }] } ] }
```

- Il documento nasce con `running` all'inizio e si aggiorna una volta alla fine. All'avvio del
  server e alla riconnessione, quelli `running` senza sessione diventano `interrupted`.
- Al più 200 voci di passo (non serve di più con 100 passi e niente cicli).
- `request_body` e `response_body` troncati a 4 KiB. **Se il passo usa una credenziale del
  portafoglio, `request_body` non si scrive affatto** (`null`, con i soli `bytes`): il segreto può
  finire nel corpo in forme che nessuna maschera riconosce. `response_body` si scrive sempre con
  ogni occorrenza del valore (e del suo base64 per `basic`) sostituita da `***`; il rischio residuo
  di un server remoto che restituisce il segreto trasformato è accettato e scritto nella §17
  (decisione del controllore, 2026-12-17).
  `vars` = valori dopo il passo (troncati a 256 caratteri).
- **Conservazione**: TTL di 7 giorni su `started_at`, come le consegne dei webhook.
- **Visibilità** (§15): con `Actuators: Lettura`. Numeri (`caller_number`, `dialed`,
  `caller.*` nelle `vars`), `http.url`, corpi e valori delle variabili solo con `PersonalData:
  Lettura`; senza, i numeri sono mascherati come nel registro chiamate e URL, corpi e valori sono
  `null` (v1, pannello e TUI). L'URL va con i corpi perché il percorso può portare il valore di
  qualunque variabile (`/verifica/{{pin}}`, `/sessione/{{token}}`, `{{caller.number}}`).
- Indici: `{ "flow.kind": 1, "flow.id": 1, started_at: -1, _id: -1 }` e il TTL.

## 15. Chi può: modulo `Actuators`

- `Module::Actuators` («Attuatori»: «Interni che eseguono una sequenza di passi: chiamate HTTP,
  audio, cifre, destinazioni»). `Elenco` vede numeri e nomi; `Lettura` il dettaglio, i passi e
  il registro; `Scrittura` crea, modifica, cancella.
- Seed **16**: `Actuators: Scrittura` al ruolo `tenant-admin`.
- Concedibile ad applicazioni e token personali **[scelta nostra]** (Ruling 21): la f4b conta 22
  moduli concedibili.
- Scrivere o cambiare un passo con un `auth` (creazione, o `PATCH` con `steps` che ne contengono
  uno; v1, pannello e TUI) richiede anche **`Vault: Scrittura`**, altrimenti 403 (Ruling P6 del
  piano, rivisto dalla revisione finale). Chi scrive l'`auth` sceglie anche l'host a cui va il
  valore: con `Vault: Elenco` basterebbe un host proprio per leggere un segreto che il livello
  `Elenco` non mostra mai (§12). `Vault: Elenco` resta il livello che serve per **elencare** le
  credenziali nei selettori del pannello e della TUI. Un `PATCH` senza `steps` non chiede nulla
  del portafoglio.

## 16. Modello dati e migrazioni

Collezione del tenant **`actuators`** (proprietario telephony):

```
{ _id, number, name, name_lower, description, enabled, allowed_extensions,
  external_class, error_sound, limits: { total_s }, steps: [ … §8.1 … ],
  created_at, updated_at }
```

- `TELEPHONY_MIGRATIONS` versione **21**: indici unici `number` e `name_lower`; `down` li toglie.
- `HEIMDALL_MIGRATIONS` (proprietario heimdall) versione **1**: indici di `flow_runs` (§14) con il
  TTL; `down` li toglie. In coda a `TENANT_MIGRATIONS`.
- Seed ACL **16** (§15).
- Nessuna migrazione dei documenti esistenti: `DestinationKind::Actuator` è un valore nuovo.

## 17. Rotte v1

| # | Metodo | Percorso | Permesso | Audit |
|---|---|---|---|---|
| 1 | GET | `/api/v1/actuators` | Actuators: Elenco | — |
| 2 | POST | `/api/v1/actuators` | Actuators: Scrittura | `actuator.create` |
| 3 | GET | `/api/v1/actuators/{id}` | Actuators: Lettura | — |
| 4 | PATCH | `/api/v1/actuators/{id}` | Actuators: Scrittura | `actuator.update` |
| 5 | DELETE | `/api/v1/actuators/{id}` | Actuators: Scrittura | `actuator.delete` |
| 6 | GET | `/api/v1/actuators/{id}/runs` | Actuators: Lettura | — |
| 7 | GET | `/api/v1/actuators/{id}/runs/{run_id}` | Actuators: Lettura | — |

- Elenco a cursore, filtri `q` (numero o nome) ed `enabled`; senza `steps` né `problems`.
  Registro a cursore (dal più recente), filtri `outcome` e `since`; l'elenco senza `steps`.
- `PATCH`: `name`, `description`, `enabled`, `allowed_extensions`, `external_class`,
  `error_sound`, `limits`, `steps` (la lista intera). `number` rifiutato (422 `field`).
- Risposte: 200, 201 (con `Location`), 204, 400, 401, 403, 404, 409 (`conflict` per numero o
  nome, `in_use`, `limit_reached`, `cycle`), 413, 422, 429.
- **422 dei passi**: `code: validation`, `field: "steps"`, `rows` con
  `{ "path": "steps.2.then.0.url", "message": "…" }` per **ogni** errore trovato (come le righe
  dei tasti dei telefoni).
- OpenAPI: tag `actuators` con la descrizione del modello (passi, variabili, modelli,
  condizioni, limiti, rete, segreti, registro); schemi `Step` (discriminato da `type`),
  `ActuatorBody`, `ActuatorDetailBody`, `NewActuatorBody`, `ActuatorPatchBody`, `FlowRunBody`,
  `FlowRunDetailBody`; `DestinationKind` con `actuator`.
- Gli inventari esistenti (`every_v1_route_is_documented_and_vice_versa`,
  `every_v1_route_declares_permission`) coprono le rotte nuove.

## 18. Pannello (solo componenti e blocchi rust-ui)

- Gruppo **«Automazioni»**: voce **«Attuatori»** (`/:tenant/admin/actuators`), con
  `Actuators: Elenco`, dopo «Credenziali».
- **Elenco**: `PageHeader` con «Nuovo attuatore» (`Button`, `Actuators: Scrittura`); tabella
  come le altre (`ListGrid`) con numero, nome, stato (`Badge` «Attivo»/«Spento»), numero di passi,
  ultimo esito (`Badge`); azioni a icone «Modifica» ed «Elimina» (`AlertDialog`; con `in_use`
  l'elenco strutturato nel dialogo). `Empty` senza attuatori.
- **Pagina dell'attuatore** (`/:tenant/admin/actuators/:id`, anche `new`): `Tabs` «Passi»,
  «Impostazioni», «Esecuzioni».
  - «Impostazioni»: `Field`+`Input` numero (solo in creazione), nome, descrizione; `Switch`
    attivo; `Select` classe esterna e audio d'errore; scelta degli interni ammessi con
    `Checkbox` in una `Popover`; `Input type=number` tempo complessivo.
  - «Passi»: **editor a lista con rami** (decisione 3). Ogni passo è una `Card` con `Badge` del
    tipo, riassunto di una riga e icone «Su», «Giù», «Modifica», «Elimina»; l'ordine si cambia
    anche trascinando (`drag_and_drop`) nella stessa lista. «Aggiungi passo» (`DropdownMenu` con
    i tipi) in fondo a ogni lista e a ogni ramo. Un `if` mostra due sotto-liste rientrate
    «Allora» e «Altrimenti» in `Collapsible`; un `http` con `on_error` ha la sotto-lista «In caso
    di errore». La modifica di un passo apre un `Sheet` con i campi del tipo: `Select` metodo,
    `Input` URL, righe di intestazioni (`Input` coppia, icona elimina), `Select` credenziale
    (elenco solo con `Vault: Elenco`, salvataggio solo con `Vault: Scrittura`, con il tipo
    accanto) e modo, `Select` tipo di corpo e `Textarea`,
    `Input type=number` tempo, `Switch` «qualunque stato», righe di estrazione; condizioni con
    `Select` variabile (predefinite e assegnate), `Select` operatore, `Input` valore; `Select`
    audio della libreria; selettore di destinazione condiviso. Suggerimento sotto i campi con
    modello: «Variabili: {{caller.number}}, …».
  - Errori del 422: `Alert` in cima con l'elenco dei percorsi tradotti («Passo 3 → Allora → passo
    1: URL non valido») e bordo d'errore sulla `Card` del passo.
  - «Esecuzioni»: tabella del registro (inizio, durata, esito `Badge`, chiamante mascherato
    secondo i permessi); una riga apre un `Sheet` con la sequenza dei passi eseguiti (percorso,
    tempi, esito, stato HTTP, ramo preso; corpi in `pre` monospazio solo con `PersonalData`).
  - `Alert` di avviso se `problems` non è vuota.
- Testi in `yggdrasil-ui/src/actuators.rs`; server function in `ui_actuators.rs`, dichiarate come
  le altre (`ui_routes_declared`). Il selettore delle destinazioni offre «Attuatore» ovunque
  (`DestinationChoices`), salvo le rotte in entrata: lì, fino al pezzo 3, il numero
  dell'attuatore si scrive come testo libero, come per caselle e sale (§27).

## 19. TUI

Schermata «Attuatori» nel menu del tenant (accanto a «Credenziali»): elenco; dettaglio con
impostazioni, passi ad albero rientrato e `problems`; creazione e modifica delle impostazioni;
**editor dei passi ad albero** (frecce per muoversi, `Invio` apre o chiude un ramo, `a` aggiunge
dopo, `A` aggiunge dentro un ramo, `e` modifica in un modulo per tipo, `d` elimina con conferma,
`K`/`J` sposta); salvataggio dell'intera lista con gli errori del 422 mostrati per percorso;
cancellazione con conferma; registro e dettaglio di un'esecuzione. Operazioni nuove in
`protocol.rs`: `ActuatorsList`, `ActuatorGet`, `ActuatorCreate`, `ActuatorUpdate`,
`ActuatorDelete`, `ActuatorRunsList`, `ActuatorRunGet`. Aggiornare il conteggio di
`op_name_is_the_wire_tag_for_every_variant`. I selettori di destinazione della TUI offrono
«attuatore».

## 20. Interfacce per i pezzi 3-6

- **Pezzo 3**: `Mode::DynamicRoute { fallback }` nel motore; argomento Stasis
  `route,{slug},{id}`; context `tenant-{slug}-dyn_{nome}` con gli stessi exten `g…`/`err` (il suo
  `err` è la destinazione di ripiego); `flow.kind = "dynamic_route"` in `flow_runs`; un secondo
  `kind` in `SecretReferences`; `DestinationKind::DynamicRoute`. Riuso senza modifiche di
  validazione, modelli, condizioni, limiti, HTTP, registro.
- **Pezzo 4**: variante `Step::Script` con `on_error` e il tempo del passo; porta `ScriptPort`
  nel motore; ritorno di variabili (stessi limiti del §9.1) o di **una destinazione fra quelle
  dichiarate nel passo** (`destinations`, statiche, con i loro exten `g…`) **[scelta nostra]**
  (Ruling 23): uno script non manda la chiamata verso un numero esterno qualunque.
- **Pezzi 5-6**: nessuna interfaccia nuova del motore.

## 21. Audit, log, segreti

- Audit: `actuator.create` (soggetto `<numero> <nome>`), `actuator.update` (campi cambiati;
  `steps` come «passi», mai il contenuto), `actuator.delete`. Attore come oggi. Le esecuzioni non
  vanno nell'audit (stanno nel registro).
- Log (`tracing`): a fine esecuzione `info` con tenant, id dell'attuatore, esito, durata, numero
  di passi; errori con codice e percorso del passo; dell'URL solo l'origine. Mai: numeri di
  telefono, valori di variabili, corpi, valori delle intestazioni, valore dei segreti, query.
- Tipi con un valore di segreto (`SecretValue`, la richiesta HTTP già costruita): `Debug` scritto
  a mano. Il corpo della richiesta preparata non è mai `Debug`.
- Errori di `reqwest` come nei webhook: testo della libreria solo a livello `debug`, senza URL.

## 22. Backup, ripristino, sicurezza

- `actuators` in `TENANT_INCLUDED`; `flow_runs` in `TENANT_EXCLUDED` (dati di esercizio, come
  `webhook_deliveries`). Il ripristino rigenera il dialplan come oggi; i `secret_id` restano
  validi perché il portafoglio si ripristina con gli stessi id.
- Nessun controllo di `check-security` nuovo **[scelta nostra]** (Ruling 22): i segreti sono
  coperti dal controllo 18, l'HTTP in chiaro è limitato a tempo di esecuzione, e i `problems`
  dell'attuatore mostrano i riferimenti rotti.

## 23. Prove

### 23.1 Test Rust

- **heimdall, unitari**: deserializzazione e `deny_unknown_fields`; validazione (ogni limite del
  §11, nomi di variabile, variabile mai assegnata, regex lunga o non valida, JSON del corpo,
  `{{` nell'host, intestazione `auth` duplicata), tutti gli errori in una volta con il percorso
  giusto; modelli con escaping per campo (CR/LF in un'intestazione, `&`/`/` nell'URL, `"` e `\`
  nel JSON); condizioni (ogni operatore, numerici con non numeri, `all`/`any`); JSON Pointer.
- **heimdall, motore** con porte finte e `tokio::time::pause`: ogni tipo di passo; fine =
  riaggancio; `goto` termina; `on_error` e `error.code`; errore senza ramo = `failed`; tempo del
  passo; tempo complessivo durante `play`, `wait`, `read_digits`; riaggancio del chiamante durante
  HTTP; risposta pigra (nessun `answer` senza audio); segreto mascherato nel registro (anche in
  base64 per `basic`); troncamenti.
- **telephony**: numero in conflitto nei due sensi (attuatore contro interno, IVR contro
  attuatore); dialplan generato (context, exten `g…` uno per destinazione distinta e stabili fra
  due generazioni, `err`, `T`, `hop_guard`, `allowed_extensions`, attuatore spento);
  `in_use` di audio, classe, interno destinazione; giro attuatore → ring group → attuatore;
  `Destination` in wire con JSON invariato.
- **server, servizio e v1** (Mongo del pool): le 7 rotte, permessi (403 senza modulo e con
  `secret_id` senza `Vault: Scrittura`), 422 con `rows`, limite 200, `number` non modificabile,
  OpenAPI; vault: cancellazione di un segreto usato → 409 con `users`; `problems` con segreto
  cancellato a mano da Mongo.
- **server, applicazione Stasis** con ARI finto (come i test di `calls_app`): argomenti non
  validi → `err`; rete di sicurezza scritta e azzerata prima di ogni `continue`; `continue` verso
  `g…`; limite di concorrenza; riconciliazione (canale senza sessione → `err`, `running` →
  `interrupted`).
- **HTTP** con server di prova sul loopback (politica dei test): segreto in intestazione,
  `basic`, `query`; redirect non seguito; risposta troppo grande; HTTP in chiaro verso un
  indirizzo non aperto → `insecure`.
- **Log**: un'esecuzione con un marcatore come valore di segreto e un numero di prova non li
  scrive nel log catturato a livello `trace` (con l'assert positivo sulla cattura).
- **Backup**: classificazione delle due collezioni.

### 23.2 Prova end-to-end: sezione f5b

In `packaging/test/in-container-test.sh`, prerequisito `f5a` (portafoglio, aiuti) e quindi
`f4a`/`16c`. Destinatario `whreceiver.py` avviato dalla sezione su `SIPP_ALT_IP` (porta propria),
con un percorso che risponde `{"status":"open"}`, uno lento (10 s) e uno 500.
1. La piattaforma apre la rete di `SIPP_ALT_IP` al tenant (`webhook-networks`); segreto `token`
   con valore marcatore; audio `f5b-ok` e `f5b-ko` caricati nella libreria.
2. `POST /api/v1/actuators` 600 «Cancello»: `http` POST in chiaro verso il destinatario con
   `bearer`, `extract` di `/status`, `if` `eq open` → `play f5b-ok` altrimenti `play f5b-ko`;
   201. Un 422 con `rows` per un passo rotto; 409 con il numero di un interno; 403 senza modulo.
3. Un telefono SIPp chiama il 600: il destinatario riceve `Authorization: Bearer <marcatore>`;
   la chiamata riceve risposta, audio (RTP in arrivo) e BYE dal server; registro `completed`
   con 3 passi, ramo `then`.
4. Percorso lento con `timeout_s: 2` e `on_error` → `play f5b-ko`: registro con `timeout` e
   durata del passo fra 2 e 3 s. Percorso 500 senza `on_error`: esito `failed`, il chiamante sente
   l'audio d'errore e la chiamata si chiude.
5. `wait 30` con `limits.total_s: 10`: chiusura entro 11 s, esito `timed_out`.
6. Attuatore spento: audio d'errore, nessuna nuova voce nel registro e nessuna richiesta al
   destinatario. `allowed_extensions` senza l'interno di prova: idem.
7. Destinazione: una rotta in entrata verso l'attuatore 600, chiamata dal trunk di prova:
   stesso esito del punto 3. Un attuatore con `goto` verso un interno: l'interno squilla e la
   chiamata compare in `yggdrasil-calls` (chiamate attive della v1).
8. Il marcatore non compare: in nessuna risposta v1 della sezione (registro compreso), nel
   giornale del servizio, nell'audit, in un `mongoexport` di `actuators` e `flow_runs`.
9. `DELETE` del segreto → 409 `in_use` con `users`; `DELETE` dell'audio `f5b-ok` → 409;
   registro senza `PersonalData`: numeri mascherati e corpi `null`.
10. Backup: `actuators` presente, `flow_runs` assente; ripristino e nuova chiamata al 600 riuscita.
11. Pulizia (attuatori, audio, segreto, rete, destinatario).

## 24. Ruling

1. Ruling: tipi dei passi in `yggdrasil-wire` e `Destination`/`DestinationKind`/`Greeting`
   spostati lì con riesportazione da telephony — UI e TUI costruiscono l'editor sugli stessi
   tipi della v1, e senza lo spostamento heimdall e telephony si citerebbero a vicenda — costo:
   un refactor meccanico (`Destination::target` diventa `target_of`), JSON e OpenAPI fissati da
   test.
2. Ruling: attuatori in `yggdrasil-telephony` (come IVR), heimdall senza telephony né ARI — il
   numero, il dialplan e il grafo dei riferimenti stanno già lì, e il motore resta provabile con
   porte finte — costo: telephony dipende da heimdall per la validazione.
3. Ruling: applicazione Stasis nuova `yggdrasil-heimdall` — riconciliazione e guasti separati dai
   servizi — costo: un WebSocket ARI in più.
4. Ruling: ritorno al dialplan con un exten `g<hash>` per destinazione nel context
   dell'attuatore — il dialplan resta l'unico a raggiungere le destinazioni (classi, priorità,
   esistenza) e una modifica in corso di chiamata non cambia la destinazione — costo: una
   destinazione tolta durante una chiamata porta all'errore.
5. Ruling: rete di sicurezza `TIMEOUT(absolute)` = limite complessivo + 15 s invece dello zero,
   azzerata prima di ogni `continue` — un server caduto a metà non lascia il chiamante appeso —
   costo: un azzeramento dimenticato chiuderebbe la conversazione della destinazione (test del
   §23.1).
6. Ruling: modelli `{{nome}}` propri, niente minijinja, escaping automatico per campo — nessuna
   logica nei modelli, nessuna iniezione — costo: niente filtri; la logica va in `if` o nello
   script.
7. Ruling: schema, host e porta dell'URL statici — SSRF e reti controllabili al salvataggio —
   costo: un host diverso per chiamante richiede due passi in un `if`.
8. Ruling: operatori `eq ne contains gt ge lt le exists regex`, maiuscole distinte, confronti
   d'ordine solo numerici, regex lineare statica di 256 caratteri — semplice da spiegare, niente
   regex catastrofiche — costo: niente lookaround né confronti di date.
9. Ruling: ramo `on_error` sul passo HTTP con `error.code`, senza ramo l'errore chiude — il
   ramo «in caso di errore» chiesto dalla scomposizione — costo: un errore dentro il ramo chiude.
10. Ruling: successo = 2xx salvo `any_status`; redirect mai seguiti — un 3xx verso un altro host
    porterebbe la chiave — costo: l'URL va scritto con la destinazione finale.
11. Ruling: estrazione con JSON Pointer (RFC 6901) — standard, già in `serde_json` — costo:
    niente filtri su array.
12. Ruling: limiti del §11 come costanti — valori prudenti per un primo rilascio — costo:
    cambiarli richiede una versione.
13. Ruling: 20 esecuzioni contemporanee per tenant e 200 per la piattaforma, oltre → errore —
    un tenant non esaurisce il server — costo: un centralino molto chiamato vede rifiuti.
14. Ruling: registro `flow_runs` comune ai due domini, TTL 7 giorni, corpi a 4 KiB visibili solo
    con `PersonalData` — come i webhook; il corpo della richiesta non si scrive se il passo usa una
    credenziale, quello della risposta si scrive con il valore mascherato — costo: un segreto
    riflesso trasformato dal server remoto (non letterale né base64) non si maschera.
15. Ruling: `ring` all'ingresso e risposta solo al primo passo con audio — una sequenza senza
    audio non addebita il chiamante — costo: dipende dalla prova del Task 1.
16. Ruling: errori, limiti e rifiuti dell'attuatore finiscono nell'exten `err` del dialplan —
    un solo percorso d'errore, uguale con il server fermo — costo: nessuno noto.
17. Ruling: attuatore disattivabile, spento = `err` senza Stasis — spegnere senza cancellare i
    riferimenti — costo: un campo in più.
18. Ruling: numero non modificabile — le destinazioni lo citano per numero, come le sale —
    costo: cambiare numero = ricreare.
19. Ruling: `allowed_extensions` facoltativa, solo per la chiamata diretta — il cancello non deve
    aprirsi per chiunque — costo: chi arriva da una destinazione non è filtrato (l'ha scelto
    l'amministratore).
20. Ruling: stessa lista di reti interne aperte dei webhook — un solo posto per la piattaforma
    — costo: aprire una rete per i webhook la apre anche ai passi HTTP (lo dice l'interfaccia).
21. Ruling: `Actuators` concedibile ad applicazioni e token personali — la v1 serve anche a
    configurare da programma — costo: un'applicazione può cambiare un attuatore; l'audit lo
    registra.
22. Ruling: nessun controllo di sicurezza nuovo — tutto è coperto dal 18, dal runtime e dai
    `problems` — costo: nessun riepilogo di piattaforma dei riferimenti rotti.
23. Ruling: lo script del pezzo 4 sceglie fra destinazioni dichiarate nel passo — dialplan
    noto in anticipo e niente frodi verso numeri esterni — costo: il pezzo 4 eredita il vincolo.
24. Ruling: variabili predefinite del §9.1 con `call.dialed` da `CALLERID(dnid)`, 64 variabili da
    4 KiB — copre DID e interno chiamato senza argomenti dal chiamante — costo: un DID riscritto
    dalla rotta non si vede.
25. Ruling: audio e destinazioni statici — si controllano, bloccano la cancellazione, danno gli
    exten `g…` — costo: le scelte dinamiche passano da un `if`.
26. Ruling: `DestinationKind::Actuator` in ogni selettore generico e attuatore nodo del grafo dei
    giri con tutti i `goto` automatici — «chiamabile da destinazione» senza eccezioni, giri
    rifiutati prima della chiamata — costo: un giro possibile solo in un ramo mai preso è
    rifiutato lo stesso.
27. Ruling: nessuna esecuzione di prova senza chiamata — un passo HTTP vero ha effetti — costo:
    si prova chiamando il numero.

## 25. Review Focus (candidati)

- Nessun percorso del valore di un segreto fuori dalla richiesta: variabili, registro
  (mascheramento prima della scrittura), log, errori di `reqwest`, `Debug`.
- Escaping dei modelli: CR/LF nelle intestazioni, host non modificabile, JSON valido.
- `TIMEOUT(absolute)` azzerato prima di **ogni** `continue` (`g…` e `err`) e nessun canale senza
  via d'uscita: server fermo, caduto, evento perso, `continue` fallito.
- Annullamento corretto su riaggancio e sul tempo complessivo; il contatore di concorrenza si
  rilascia sempre.
- Exten `g…` stabili e unici; destinazioni `external` con la classe; `hop_guard`.
- Spazio dei numeri nei due sensi; `in_use` e giri con il nodo attuatore.
- Spostamento di `Destination` in wire senza cambiare JSON né OpenAPI.
- Permessi: `PersonalData` nel registro (anche per `http.url`), `Vault: Scrittura` per usare
  un `secret_id`.

## 26. Lasciato a chi costruisce

- Nomi interni di porte, moduli e tipi; forma esatta del riassunto di un passo nel pannello e
  nella TUI.
- Posizione della voce «Attuatori» nel menu della TUI.
- Testo esatto dei messaggi di validazione.

## 27. Deviazioni nate dalla costruzione (revisione finale, 2026-12-17)

- **§7.2, ammissione**: prima della rete di sicurezza il server legge `CONTEXT` del canale via
  ARI, poi tenant e attuatore da MongoDB; controlla che il canale stia nel context
  `actuator_context(slug, numero)` del suo attuatore (difesa in profondità: altrimenti `err`
  senza documento), che l'attuatore sia acceso e che ci sia un posto nel limite di
  concorrenza. La rete di sicurezza è quindi la prima azione **sul canale**, non la prima
  dell'intera sessione: tutto deve stare nei 3 s di `s`, con un `warn` oltre 2 s. Se il
  canale cade durante queste letture (per esempio `T` scattato dopo un MongoDB lento), la
  sessione esce senza toccarlo: niente rete di sicurezza, niente `continue`, niente
  riaggancio (taglierebbe l'audio d'errore del dialplan) e nessun documento.
- **§7.2, `goto` non raggiunto**: `failed`, codice `call`, con il percorso del passo `goto`
  (`RunEnd::Goto` porta il percorso).
- **§12 e §14, URL nel registro**: sempre senza query né frammento, in ogni `mode`, invece del
  `?…` del solo modo `query`. Il percorso resta e, potendo portare valori di variabili, si
  vede solo con `PersonalData: Lettura` (§14).
- **§12, maschera del modo `query`**: oltre al valore in chiaro e al base64 di `basic`, il
  registro maschera anche la forma percent-encoded del valore (esadecimale maiuscolo e
  minuscolo), quella che un server rimanda negli errori citando l'URL.
- **§15, Ruling P6**: scrivere un `auth` chiede `Vault: Scrittura`, non `Vault: Elenco` (rischio
  e difesa nella §12).
- **§13.2 e §18, «Attuatore ovunque»**: non vale ancora per le rotte in entrata (pannello e TUI):
  lì il numero dell'attuatore si scrive come testo libero, come per caselle e sale. Gli
  attuatori entrano in `InboundFormOptions` con il pezzo 3, insieme a `DynamicRoute`.
- **Audio e riaggancio (`HANGUP_GRACE`)**: Asterisk manda `PlaybackFinished` prima della caduta
  del canale, quindi un riaggancio durante un audio poteva chiudere come `completed`. Se un
  audio finisce prima della sua durata nota, la porta aspetta fino a 1,5 s la caduta del
  canale (`HANGUP_GRACE`, correzione `ce4655e`, trovata dalla f5b). Costo: con un
  `duration_ms` sbagliato nella libreria, ogni `play` può perdere fino a 1,5 s.
- **Nome di un test del Review Focus 4**: il permesso che si rilascia anche su panic è provato
  da `permit_released_on_drop_and_panic` (`heimdall/src/concurrency.rs`), non da
  `permit_released_on_panic`.
