# Migrazione della configurazione del tenant, parte b (Fase 4, pezzo 7b) — spec

Data: 2026-12-12. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 7 — Migrazione della configurazione del tenant» (con la nota del 2026-12-12), le
«Convenzioni della v1» e le «Regole comuni a tutti i pezzi». Modello: la spec del pezzo 7a,
`docs/superpowers/specs/2026-12-10-phase4-tenant-config-a-design.md`, di cui questa riprende
regole, forma e mappatura degli errori senza ripeterle dove non cambiano. Parte da `develop`
dopo il merge del pezzo 7a (`1397838`) e i commit di questa spec e del suo piano; branch
`feat/phase4-tenant-config-b`. Sezione di prova nuova **f4h**. Nessuna migrazione di dati,
nessun seed delle ACL, nessun modulo RBAC nuovo, nessuna ADR.

Il pezzo 7b porta nella v1 le applicazioni di chiamata e i servizi rimasti sulla REST di oggi:
audio, IVR, ring group, paging, parcheggio, conferenze, caselle vocali (compresa
`/{tenant}/extensions/{number}/voicemail`), registrazioni (compresa `/{tenant}/settings/recordings`)
e code (Ruling 1 della spec di 7a). Dopo 7b nessuna rotta di configurazione del tenant resta
sulla REST di oggi; restano solo le rotte di piattaforma e provisioning del pezzo 8 e le rotte
interne del pannello.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta del redattore]** e raccolte in fondo (§30) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Dopo 7a un integratore crea interni, trunk e rotte con un token, ma la chiamata che arriva su
un DID finisce quasi sempre in un IVR, un ring group o una coda, e quelle risorse sono ancora su
una REST nata per le prove: form urlencoded per le code, multipart per l'audio, `PUT` che
azzerano i campi assenti, elenchi senza paginazione, una pagina a numero per le registrazioni,
campi `_id` nelle risposte di paging e parcheggio, nessuna descrizione OpenAPI, nessun Bearer.

Alla fine di 7b uno sviluppatore con un token che ha `Sounds`, `Ivr`, `RingGroups` e `Queues` in
scrittura carica l'audio di benvenuto, crea una coda con gli operatori, un ring group e un IVR
che porta alla coda, collega il DID con la rotta in entrata di 7a, e la chiamata dell'operatore
esterno ascolta il benvenuto e arriva all'operatore della coda; poi legge le registrazioni e i
messaggi vocali con i loro permessi di privacy. Tutto in JSON, con l'OpenAPI e l'audit.

## 2. Obiettivi

1. **Rotte v1** per le nove famiglie di 7b (§7-§15) con le convenzioni della scomposizione e le
   regole del §6 della spec di 7a.
2. **OpenAPI**: ogni rotta nuova con `#[utoipa::path]`, schemi delle risorse e dei corpi con tipi
   v1 propri (mai tipi d'archivio con `_id` o `created_at`), 401, 403, 404, 409, 413, 422, 429 e
   503 documentati dove possono accadere; inventario verde (§21).
3. **Permessi** uguali a quelli di oggi per modulo e livello (§19.1), con test 200/401/403 per
   ogni rotta, e il secondo permesso `PersonalData: Lettura` dove oggi c'è (§13, §14).
4. **Audit** di ogni scrittura e di ogni comando della v1 con l'utente o l'applicazione come
   attore, mai un segreto né un numero di un chiamante (§19.2).
5. **Reload di Asterisk** come oggi, con al più una rigenerazione per richiesta (§20).
6. **Rotte vecchie tolte**: 60 delle 66 rotte di `sounds.rs`, `ivrs.rs`, `ring_groups.rs`,
   `paging.rs`, `parking.rs`, `conferences.rs`, `voicemail/rest.rs`, `recordings/rest.rs` e
   `queues.rs` spariscono con i loro moduli; le 6 che il pannello apre dal browser passano a
   `panel_files.rs` come rotte interne del pannello (§16).
7. **Verifiche convertite**: i test Rust (§24), le sezioni end-to-end e la demo (§25).
8. **Prova end-to-end f4h** (§26) su debian-12 e alpine-3.22.
9. **Chiusura della REST di configurazione**: nessuna `PermissionDeclaration` con un percorso
   `/{tenant}/…` di configurazione del tenant resta, salvo le rotte interne del pannello.

## 3. Non obiettivi (questo pezzo)

- Telefoni, provisioning, firmware, TFTP, SIP TLS, sicurezza, backup, impostazioni della
  piattaforma, approvazione dei trunk: pezzo 8 (che cancella il router vecchio).
- Pannello web e TUI: invariati (§22), comprese le sei rotte interne del pannello, che non
  cambiano percorso né comportamento.
- Audit delle scritture fatte dal pannello e dalla TUI (Ruling 7 della spec di 7a, backlog della
  Fase 11).
- Eventi nuovi per code, conferenze o parcheggio sul WebSocket del pezzo 3: le viste «dal vivo»
  restano letture (`…/live`).
- Le voci del backlog della Fase 11 lasciate da 7a (rigenerazione transazionale, `ETag`, `field`
  dei campi sconosciuti, tipi annidati tolleranti, paginazione nei servizi): valgono anche per 7b
  e restano nel backlog, salvo dove detto.
- Registrazione di un audio dal telefono (`phone_code`): resta del dialplan; la v1 crea la voce
  e ne cambia il codice.

## 4. Anti-obiettivi

- Una rotta vecchia che risponde ancora come API dopo il merge (salvo le sei del §16, solo con la
  sessione), o una rotta v1 senza permesso dichiarato, descrizione OpenAPI o test 401/403.
- Un `PATCH` che cambia un campo assente, o che scrive a metà quando una parte non è valida.
- Un PIN di casella o di conferenza nell'audit, nel log, nel `Debug` o in una risposta.
- Un numero o un nome di un chiamante esterno in chiaro per chi non ha `PersonalData: Lettura`
  (messaggi, registrazioni, viste dal vivo), o nell'audit per chiunque.
- L'audio di un messaggio vocale o di una registrazione servito a chi non ha il secondo permesso,
  o senza la voce d'audit.
- Un messaggio d'errore della v1 che riporta il testo di una libreria (decodifica dell'audio,
  multipart, ARI, AstDB, MongoDB): il dettaglio va nel log, la risposta ha un testo nostro.
- Un test o una sezione end-to-end convertiti che controllano meno di prima.
- Un link del pannello (ascolto, download, caricamento dell'audio) che smette di funzionare.

## 5. Stato attuale

- **v1 dopo 7a**: `api_v1/` con `V1_ROUTES` e i sei moduli di 7a uniti da `all_routes()` e
  `openapi()`; `page::paginate`, `ApiError::invalid_field` (422 con `field`), mappatura
  `Malformed` → 422 e `Unavailable` → 503 `unavailable`, `services::config_audit` con
  `ConfigAction`, `double_option`, fixture v1 dei test e contatore dei reload in
  `tests/it/common/`, feature `openapi` di `yggdrasil-telephony` (già derivata su `Destination`,
  `RecordOption`, i tipi di `voicemail.rs` e `recording.rs` usati da 7a).
- **REST di oggi da togliere o spostare** (66 rotte, prefisso `/{tenant}`, sessione del pannello):

  | Modulo del codice | Rotte | Modulo RBAC | Forma di oggi |
  |---|---|---|---|
  | `sounds.rs` | 7 | `Sounds` | multipart in creazione e caricamento, form in modifica |
  | `ivrs.rs` | 5 | `Ivr` | JSON, `PUT` che sostituisce con i predefiniti |
  | `ring_groups.rs` | 5 | `RingGroups` | JSON, come sopra |
  | `paging.rs` | 5 | `Paging` | JSON, risposta con `_id` |
  | `parking.rs` | 6 (con `…/live`) | `Parking` | JSON, risposta con `_id` |
  | `conferences.rs` | 12 (con `…/live` e 6 comandi) | `Conferences` | JSON, PIN `keep`/`set` |
  | `voicemail/rest.rs` | 8 (casella dell'interno, caselle, messaggi, ascolto, download, sposta, cancella) | `Extensions`, `Voicemail` (+ `PersonalData`) | JSON, messaggio indicato con `{folder}/{index}/{id}` |
  | `recordings/rest.rs` | 7 (con `/settings/recordings`) | `CallRecordings` (+ `PersonalData`) | JSON, pagina a numero, date `AAAA-MM-GG`, millisecondi Unix |
  | `queues.rs` | 11 (con `…/settings`, `…/live` e 4 comandi d'operatore) | `Queues` | form in creazione e modifica, JSON in `…/settings` |

  Codici di oggi: `POST` 201; `PUT` 200 spesso senza corpo; `DELETE` 204 (200 per le code);
  comandi 200 senza corpo; `Malformed` 400.
- **Il pannello usa sei di queste rotte direttamente dal browser** (verificato nel codice il
  2026-12-12): `GET` e `PUT /{tenant}/sounds/{name}/file` (lettore e caricamento con XHR
  multipart, `yggdrasil-ui/src/pages/sounds.rs`), `GET /{tenant}/recordings/{id}/audio|download`
  (`pages/recordings.rs`, test `ui_recordings`), `GET
  /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio|download`
  (`pages/voicemail.rs`, test `ui_voicemail`). Tutto il resto del pannello e la TUI passano per
  server function e `services::*`.
- **Servizi**: `services::{sounds, ivrs, ring_groups, paging, parking, conferences, voicemail,
  recordings, queues, queue_agents}`. Le scritture di configurazione chiamano
  `regenerate_and_reload`; ascolto, download e cancellazione di registrazioni e messaggi
  scrivono già l'audit (`voicemail.listen`, `voicemail.download`, `recording.listen`,
  `recording.download`, `recording.delete`) con l'utente passato dal chiamante.
- **Test Rust** che usano le rotte di 7b: 7 file più 2 d'inventario (§24).
- **End-to-end**: righe di `packaging/test/in-container-test.sh` con percorsi di 7b (grep del
  2026-12-12, righe grezze, commenti e testi dei `check` compresi): 16d 2, 16f 2, 16i 28, 16j 15,
  16k 33, 16l 53, 16n 6, 16p 4, 16u 3, f4d 1, f4f 11; in più i filtri dell'OpenAPI della f4a e
  della f4g (§25.1). `packaging/dev/demo-provision.sh` ne usa 9 (§25.3).

## 6. Regole comuni

Valgono tutte le regole del §6 della spec di 7a (forma, scrittura, elenchi con `paginate`, errori,
permessi), con queste precisazioni per 7b:

- **Tipi v1 propri** per ogni risposta **[scelta del redattore]**: `PageGroup` e `ParkingLot` del
  dominio hanno `_id`, `ConferenceRoom` ha i PIN, `QueueInfo` non ha la configurazione completa;
  la v1 dichiara `SoundView`, `IvrView`, `RingGroupView`, `PageGroupView`, `ParkingLotView`,
  `ConferenceRoomView` (v1), `VoicemailBoxView` (v1), `VoicemailMessage`, `RecordingView` (v1),
  `QueueView` con `From` dai tipi del servizio. Schemi d'archivio mai nel documento (lezione dei
  nomi `ClassInfo`/`ScheduleInfo` di 7a).
- **Date RFC 3339 in UTC** dove oggi ci sono millisecondi Unix (`updated_at_ms`, `started_ms`,
  `ended_ms`, `received_ms`) o giorni `AAAA-MM-GG` nei filtri delle registrazioni.
- **`PATCH` dappertutto dove oggi c'è un `PUT` che sostituisce**: IVR, ring group, paging,
  parcheggio, conferenze, code e casella vocale hanno tutti i campi in un corpo unico; nella v1
  sono campi del `PATCH` della risorsa, liste e oggetti annidati compresi (come `allowed_routes`
  e `rules` di classi e orari in 7a). Sotto-risorse `PUT` solo dove oggi c'è una rotta separata
  per un oggetto che si sostituisce intero: nessuna in 7b, perché `…/settings` della coda è la
  coda intera e confluisce nel `PATCH` **[scelta del redattore]**.
- **Segreti in scrittura**: `user_pin`, `admin_pin` (conferenze) e `pin` (casella) nel `PATCH`
  sono stringhe; assente = resta, `null` = tolto, stringa = nuovo valore (`double_option`). Le
  letture hanno solo `*_pin_set`. Il `Debug` dei corpi li oscura. La forma `{"set": …}`/`"keep"`
  di oggi non entra nella v1 **[scelta del redattore]**.
- **Comandi** (conferenze, operatori delle code): `POST` senza corpo, risposta **204**; lo stato
  si legge da `…/live` **[scelta del redattore]**.
- **File**: niente multipart nella v1 (convenzione «solo JSON»; il precedente è
  `POST /api/v1/contacts/import` con il corpo `text/csv`). Un file si manda come corpo grezzo
  con il suo `Content-Type`, si scarica come corpo grezzo; oltre il limite 413 `validation` su
  `file` **[scelta del redattore]**.
- **Messaggi d'errore**: un errore di decodifica dell'audio, di ARI o di AstDB dà un testo
  italiano nostro e generico; il testo della libreria va nel log a livello `info` o `warn`
  (lezione della prova SMTP di 7a).
- **Ordine e chiavi degli elenchi**: quello di oggi, salvo dove detto; la chiave di `paginate`
  ha lo stesso ordine lessicale (numeri riempiti di zeri, lezione P6 di 7a). Il Task 1 del piano
  verifica l'ordine di ogni elenco di oggi.

## 7. Audio (`Sounds`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/sounds` | `GET /api/v1/sounds` | Sounds: Elenco |
| `POST /{t}/sounds` (multipart) | `POST /api/v1/sounds` (JSON) | Sounds: Scrittura |
| `GET /{t}/sounds/{name}` | `GET /api/v1/sounds/{name}` | Sounds: Elenco |
| `PUT /{t}/sounds/{name}` (form) | `PATCH /api/v1/sounds/{name}` | Sounds: Scrittura |
| `DELETE /{t}/sounds/{name}` | `DELETE /api/v1/sounds/{name}` | Sounds: Scrittura |
| `GET /{t}/sounds/{name}/file` | `GET /api/v1/sounds/{name}/file`; la vecchia resta rotta del pannello (§16) | Sounds: Elenco |
| `PUT /{t}/sounds/{name}/file` (multipart) | `PUT /api/v1/sounds/{name}/file` (corpo grezzo); la vecchia resta rotta del pannello | Sounds: Scrittura |

- Risorsa `SoundView`: `name`, `description`, `duration_ms`, `origin` (`SoundOrigin` del dominio:
  caricato, registrato dal telefono, in attesa…), `phone_code`, `updated_at` (RFC 3339),
  `used_by` (chi lo usa). Elenco per `name`, filtri `q` (nome o descrizione) e `origin`.
- `POST`: `{"name", "description"?, "phone_code"?}` → voce in attesa
  (`services::sounds::create_pending`), 201. Il file arriva con `PUT …/file`: una creazione con
  file in una richiesta sola vorrebbe il multipart **[scelta del redattore]**.
- `PATCH`: `description` e `phone_code` (`null` toglie), servizio `sounds::patch` sopra
  `update`.
- `PUT …/file`: corpo `audio/wav` o `audio/mpeg` (un altro `Content-Type` è 422 `validation`
  su `file`, Ruling 13), al più `MAX_SOUND_BYTES` (413 dal `Content-Length` o appena
  superato), conversione con `services::sounds::upload`; 200 con la
  risorsa. Un file che non si decodifica è 422 su `file` con un testo nostro.
- `GET …/file`: `audio/wav`, `X-Content-Type-Options: nosniff`; 404 per una voce in attesa o
  senza file. Nessuna voce d'audit (come oggi: l'audio della libreria non è un dato personale).
- `DELETE`: 204; audio usato 409 `in_use` con `users` (`used_by`).

## 8. IVR (`Ivr`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/ivrs` | `GET /api/v1/ivrs` | Ivr: Elenco |
| `POST /{t}/ivrs` | `POST /api/v1/ivrs` | Ivr: Scrittura |
| `GET /{t}/ivrs/{name}` | `GET /api/v1/ivrs/{name}` | Ivr: Elenco |
| `PUT /{t}/ivrs/{name}` | `PATCH /api/v1/ivrs/{name}` | Ivr: Scrittura |
| `DELETE /{t}/ivrs/{name}` | `DELETE /api/v1/ivrs/{name}` | Ivr: Scrittura |

- `IvrView` = i campi di `IvrInfo`: `name`, `number`, `greeting`, `options` (mappa tasto →
  `Destination`), `timeout_s`, `timeout_repeats`, `no_input`, `invalid_sound`,
  `invalid_attempts`, `invalid`, `direct_dial`, `external_class`. Elenco per `name`, filtro `q`
  (nome o numero).
- `POST`: `name` più i campi di `IvrInput` (obbligatori `greeting`, `no_input`, `invalid`; gli
  altri con i predefiniti del dominio). `PATCH`: ogni campo; `number`, `invalid_sound`,
  `external_class` con `null` che toglie; `options` intera.
- Errori del servizio di oggi: nome o numero già usati 409 `duplicate`; destinazione mancante 422
  su `destinations` (il campo del servizio), classe esterna obbligatoria 422 su
  `external_class`; IVR usato da rotte o altre applicazioni 409 `in_use`.

## 9. Ring group (`RingGroups`)

Stesse cinque rotte dell'IVR su `/api/v1/ring-groups` e `/api/v1/ring-groups/{name}` (Elenco per
elenco e dettaglio, Scrittura per le scritture). `RingGroupView` = `RingGroupInfo` (`name`,
`number`, `strategy`, `members` di `RingMember`, `ring_s`, `no_answer`, `cid_prefix`,
`confirm_external`, `external_class`). `POST` con `name`, `members` e `no_answer` obbligatori;
`PATCH` con ogni campo (`number`, `cid_prefix`, `external_class` con `null`; `members` intera).
Elenco per `name`, filtri `q` e `member` (numero di un interno membro).

## 10. Paging (`Paging`)

Stesse cinque rotte su `/api/v1/page-groups` e `/api/v1/page-groups/{name}`. `PageGroupView`:
`name`, `number`, `members`, `mode`, `skip_busy`, `auto_answer`, `max_seconds`,
`allowed_classes` (mai `_id`). `POST` con `name`, `number`, `members` obbligatori; `PATCH` con
ogni campo (`allowed_classes` intera, `[]` = tutte le classi come oggi). Elenco per `name`,
filtri `q` e `member`.

## 11. Parcheggio (`Parking`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/parking-lots` | `GET /api/v1/parking-lots` | Parking: Elenco |
| `POST /{t}/parking-lots` | `POST /api/v1/parking-lots` | Parking: Scrittura |
| `GET /{t}/parking-lots/{name}` | `GET /api/v1/parking-lots/{name}` | Parking: Elenco |
| `GET /{t}/parking-lots/{name}/live` | `GET /api/v1/parking-lots/{name}/live` | Parking: Elenco |
| `PUT /{t}/parking-lots/{name}` | `PATCH /api/v1/parking-lots/{name}` | Parking: Scrittura |
| `DELETE /{t}/parking-lots/{name}` | `DELETE /api/v1/parking-lots/{name}` | Parking: Scrittura |

- `ParkingLotView`: `name`, `number`, `first_slot`, `slot_count`, `timeout_s`, `on_timeout`,
  `fallback`, `music_class`, `announce_slot` (mai `_id`). Elenco per `name`, filtro `q`.
- `PATCH`: ogni campo (`music_class` con `null`). Ridurre gli slot togliendone di occupati: 409
  `in_use` con `users` (`slot N`), come oggi.
- `…/live`: `ParkingLive` di oggi (`name`, `timeout_s`, `slots` con `slot`, `state`, `caller`,
  `parked_by`, `parked_s`, `remaining_s`); `caller` completo solo con `PersonalData: Lettura`
  (`V1Caller::permits`), censurato senza, come oggi con la sessione. Un oggetto, non una
  collezione a pagine (gli slot sono al più 255).

## 12. Conferenze (`Conferences`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/conference-rooms` | `GET /api/v1/conference-rooms` | Conferences: Elenco |
| `POST /{t}/conference-rooms` | `POST /api/v1/conference-rooms` | Conferences: Scrittura |
| `GET /{t}/conference-rooms/{number}` | `GET /api/v1/conference-rooms/{number}` | Conferences: Elenco |
| `GET /{t}/conference-rooms/{number}/live` | `GET /api/v1/conference-rooms/{number}/live` | Conferences: Elenco |
| `PUT /{t}/conference-rooms/{number}` | `PATCH /api/v1/conference-rooms/{number}` | Conferences: Scrittura |
| `DELETE /{t}/conference-rooms/{number}` | `DELETE /api/v1/conference-rooms/{number}` | Conferences: Scrittura |
| `POST …/participants/{channel}/mute` | `POST /api/v1/conference-rooms/{number}/participants/{channel}/mute` | Conferences: Scrittura |
| `POST …/participants/{channel}/unmute` | `POST /api/v1/conference-rooms/{number}/participants/{channel}/unmute` | Conferences: Scrittura |
| `POST …/participants/{channel}/kick` | `POST /api/v1/conference-rooms/{number}/participants/{channel}/kick` | Conferences: Scrittura |
| `POST …/{number}/lock` | `POST /api/v1/conference-rooms/{number}/lock` | Conferences: Scrittura |
| `POST …/{number}/unlock` | `POST /api/v1/conference-rooms/{number}/unlock` | Conferences: Scrittura |
| `POST …/{number}/end` | `POST /api/v1/conference-rooms/{number}/end` | Conferences: Scrittura |

- Risorsa = `ConferenceRoomView` del dominio (`name`, `number`, `user_pin_set`, `admin_pin_set`,
  `max_members`, `wait_for_admin`, `end_on_admin_leave`, `muted_on_join`, `announce_count`,
  `join_leave_sound`, `music_class`, `trunk_reachable`, `record`, `record_announce_sound`), mai i
  PIN. Elenco per `number`, filtro `q` (nome o numero).
- `POST`: `number`, `name` obbligatori, gli altri facoltativi con i predefiniti; `user_pin` e
  `admin_pin` stringhe facoltative. `PATCH`: ogni campo; `user_pin`/`admin_pin` come al §6;
  `music_class` e `record_announce_sound` con `null` (`null` sull'avviso = quello predefinito).
  Le regole del dominio restano (PIN numerici, moderatore diverso dai partecipanti, sala
  raggiungibile dai trunk solo con PIN: 422 sul campo, `trunk_reachable` per il conflitto).
- Ogni scrittura rigenera; i comandi no. Le sei rotte dei comandi sono percorsi distinti nella
  v1 (oggi un parametro `{command}`), perché ognuno ha la sua riga nell'inventario e
  nell'OpenAPI.
- Comandi: 204; senza applicazione ARI collegata 503 `unavailable`; canale che non è in quella
  sala del tenant 404 `not_found`. `…/live` come oggi (`ConferenceLive`, `caller` con
  `PersonalData`).

## 13. Caselle vocali

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/extensions/{number}/voicemail` | `GET /api/v1/extensions/{number}/voicemail` | Extensions: Lettura |
| `PUT /{t}/extensions/{number}/voicemail` | `PATCH /api/v1/extensions/{number}/voicemail` | Extensions: Scrittura |
| `GET /{t}/voicemail-boxes` | `GET /api/v1/voicemail-boxes` | Voicemail: Elenco |
| `GET /{t}/voicemail-boxes/{number}/messages` | `GET /api/v1/voicemail-boxes/{number}/messages` | Voicemail: Elenco |
| `GET …/messages/{folder}/{index}/{id}/audio` e `…/download` | `GET /api/v1/voicemail-boxes/{number}/messages/{id}/audio`; le due vecchie restano rotte del pannello (§16) | Voicemail: Elenco + PersonalData: Lettura |
| `PUT …/messages/{folder}/{index}/{id}/folder` | `PATCH /api/v1/voicemail-boxes/{number}/messages/{id}` | Voicemail: Scrittura |
| `DELETE …/messages/{folder}/{index}/{id}` | `DELETE /api/v1/voicemail-boxes/{number}/messages/{id}` | Voicemail: Scrittura |

- **Casella dell'interno** (sotto-risorsa dell'interno, modulo `Extensions` come oggi): risorsa
  `VoicemailBoxView` (v1) = la `BoxStatus` di oggi: i campi di `VoicemailBoxView` del dominio
  (`enabled`, `pin_set`, `email`, `attach`, `delete_after_email`, `language`, `max_seconds`,
  `max_messages`, `skip_pin_on_own_phone`), le opzioni dell'interno (`on_no_answer`, `on_busy`,
  `on_unavailable`, `ring_seconds`), `greetings`, `new`, `old`. `GET` 404 se l'interno non
  esiste. `PATCH` con ogni campo: `pin` come al §6, `email` e `language` con `null` (lingua del
  tenant); servizio nuovo `voicemail::patch_box` che legge la casella, unisce, valida e scrive
  una volta. Oggi il `PUT` sostituisce e accende le opzioni assenti: nella v1 il campo assente
  resta **[scelta del redattore]**.
- **Caselle**: `BoxSummary` (`extension`, `enabled`, `new`, `old`), ordine per `extension`,
  filtro `enabled`.
- **Messaggi**: risorsa `VoicemailMessage`: `id`, `folder` (`inbox`/`old`), `caller`,
  `caller_name`, `received_at` (RFC 3339), `duration_s`; numeri e nomi esterni completi solo con
  `PersonalData: Lettura`. Ordine dal più recente (`received_at`, poi `id`), filtro `folder`.
  L'indice `msgNNNN` non entra nella v1: cambia a ogni rinumerazione **[scelta del redattore]**.
- **Indirizzo di un messaggio**: solo `{id}`, la chiave stabile di `spool::VmMessage` che non
  cambia con rinumerazioni e spostamenti. Un servizio nuovo `voicemail::locate(state, ctx,
  number, id) -> MessageRef` legge le due cartelle e dà la riga (prima copia, come lo spool);
  le funzioni di oggi lavorano poi sulla riga. Un `id` che non c'è 404; la riga cambiata fra
  `locate` e l'azione dà il 409 `conflict` di oggi **[scelta del redattore]**.
- **Audio**: `GET …/messages/{id}/audio` serve il file con il suo `Content-Type`,
  `Cache-Control: no-store` e `Content-Disposition: attachment`; senza `PersonalData: Lettura` 403
  `forbidden` (controllo nel handler dopo la guardia); voce d'audit `voicemail.download` con
  l'attore della credenziale, la casella come soggetto, mai il chiamante. Una sola rotta per
  ascolto e download: per un programma sono la stessa lettura **[scelta del redattore]**.
- `PATCH …/messages/{id}`: `{"folder": "inbox" | "old"}` (unico campo), 200 con il messaggio
  riletto. `DELETE` 204.

## 14. Registrazioni (`CallRecordings`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/recordings` | `GET /api/v1/recordings` | CallRecordings: Lettura |
| `GET /{t}/recordings/{id}` | `GET /api/v1/recordings/{id}` | CallRecordings: Lettura |
| `GET /{t}/recordings/{id}/audio` e `…/download` | `GET /api/v1/recordings/{id}/audio`; le due vecchie restano rotte del pannello (§16) | CallRecordings: Lettura |
| `DELETE /{t}/recordings/{id}` | `DELETE /api/v1/recordings/{id}` | CallRecordings: Scrittura |
| `GET /{t}/settings/recordings` | `GET /api/v1/settings/recordings` | CallRecordings: Lettura |
| `PUT /{t}/settings/recordings` | `PATCH /api/v1/settings/recordings` | CallRecordings: Scrittura |
| `PUT …` con `dry_run` | `GET /api/v1/settings/recordings/retention-preview?retention_days=N` | CallRecordings: Lettura |

- Risorsa `RecordingView` (v1): `id`, `linkedid`, `origin`, `started_at`, `ended_at` (RFC 3339),
  `duration_s`, `size_bytes`, `caller`, `called`, `extensions`, `missing`; numeri esterni con
  `PersonalData` come oggi.
- **Elenco a cursore vero**, dal più recente, come lo storico della v1 (pezzo 2): chiave
  `started_at` in millisecondi e `_id`, ricerca a cursore nel dominio
  (`recording::search_after`, accanto a `recordings_page` che il pannello continua a usare) e
  `services::recordings::search` con `services::page::{PageRequest, Page}` **[scelta del
  redattore]**: le registrazioni crescono senza limite e non si paginano in memoria. Filtri:
  `from`, `to` (RFC 3339, come `/api/v1/cdr`), `number`, `extension`, `origin`; valore non
  valido 422 sul campo. `used_bytes` di oggi passa alle impostazioni (sotto).
- **Audio**: `GET …/{id}/audio` con `Range` (206 e 416 come oggi: la funzione che legge gli
  intervalli passa in un modulo comune usato da v1 e pannello), `Content-Disposition: attachment`,
  voce d'audit `recording.download` con l'attore della credenziale. File sparito dal disco 404
  con il messaggio di oggi.
- `DELETE` 204, voce d'audit `recording.delete` del servizio, con l'attore della credenziale.
- **Impostazioni**: `GET` → `{retention_days, announce_sound, used_bytes}`; `PATCH` con
  `retention_days` (1-3650) e `announce_sound` (`null` = il bip), rigenera solo se cambia
  l'audio, come oggi; voce `settings.recordings` con i nomi dei campi. L'anteprima della
  conservazione è una lettura a parte (`{"retention_days", "expired"}`) invece di un `dry_run`
  in una scrittura **[scelta del redattore]**.
- Le funzioni `services::recordings::audio` e `delete` prendono già l'attore come stringa: la v1
  passa `V1Caller::audit_name()`, il pannello l'id dell'utente come oggi.

## 15. Code (`Queues`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/queues` | `GET /api/v1/queues` | Queues: Elenco |
| `POST /{t}/queues` (form) | `POST /api/v1/queues` | Queues: Scrittura |
| `GET /{t}/queues/{number}` | `GET /api/v1/queues/{number}` | Queues: Lettura |
| `PUT /{t}/queues/{number}` (form) | `PATCH /api/v1/queues/{number}` | Queues: Scrittura |
| `PUT /{t}/queues/{number}/settings` | `PATCH /api/v1/queues/{number}` | Queues: Scrittura |
| `DELETE /{t}/queues/{number}` | `DELETE /api/v1/queues/{number}` | Queues: Scrittura |
| `GET /{t}/queues/{number}/live` | `GET /api/v1/queues/{number}/live` | Queues: Elenco |
| `POST …/agents/{extension}/login` | `POST /api/v1/queues/{number}/agents/{extension}/login` | Queues: Scrittura |
| `POST …/agents/{extension}/logout` | `POST /api/v1/queues/{number}/agents/{extension}/logout` | Queues: Scrittura |
| `POST …/agents/{extension}/pause` | `POST /api/v1/queues/{number}/agents/{extension}/pause` | Queues: Scrittura |
| `POST …/agents/{extension}/resume` | `POST /api/v1/queues/{number}/agents/{extension}/resume` | Queues: Scrittura |

- Risorsa `QueueView`: `number` più tutti i campi di `QueueSettings` (`display_name`, `strategy`,
  `members`, `moh`, `join_sound`, `announce_every_s`, `announce_position`, `announce_holdtime`,
  `periodic_sound`, `max_wait_s`, `on_timeout`, `max_len`, `on_full`, `on_no_agents`,
  `agent_ring_s`, `retry_s`, `wrapup_s`, `dynamic_agents`, `record`), in elenco e in dettaglio
  **[scelta del redattore]**: oggi l'elenco e il dettaglio danno solo `QueueInfo` e il resto si
  legge dal pannello. Elenco per `number`, filtri `q` e `member` (interno fra `members` o
  `dynamic_agents`).
- `POST`: `number`, `display_name`, `strategy`, `members` (lista JSON, non più la stringa con le
  virgole), come la creazione di oggi; il resto con `PATCH`. 201 con la coda.
- `PATCH`: ogni campo di `QueueSettings`; `join_sound`, `periodic_sound`, `max_wait_s`,
  `on_timeout`, `max_len`, `on_full`, `on_no_agents` con `null`; liste intere. Servizio
  `queues::patch` sopra `update_queue_settings` (che fa già tutti i controlli del dominio e fa
  uscire gli operatori tolti), una rigenerazione.
- `DELETE` 204 (oggi 200); coda usata da rotte, IVR o altre code 409 `in_use` con `users`
  (`queue_references`).
- `…/live`: `QueueLive` di oggi (`agents` con `extension`, `logged_in`, `paused`, `in_call`,
  `static_member`; `waiting`). Comandi d'operatore: 204; interno che non è operatore della coda
  422 su `extension` (errore di oggi); AstDB non raggiungibile 503 `unavailable`.

## 16. Rotte interne del pannello

Sei rotte di oggi le apre il browser del pannello e restano **dove sono**, con la sola sessione e
i permessi di oggi (convenzioni della scomposizione, ultimo punto; precedente: §12 della spec del
pezzo 2). Passano in `panel_files.rs`, ciascuna con la sua `PermissionDeclaration` di oggi e un
`PanelRoute { route, reason }`:

| Rotta interna | Chi la usa | Permesso di oggi |
|---|---|---|
| `GET /{tenant}/sounds/{name}/file` | lettore dell'audio nella libreria | Sounds: Elenco |
| `PUT /{tenant}/sounds/{name}/file` | caricamento XHR multipart dalla libreria | Sounds: Scrittura |
| `GET /{tenant}/recordings/{id}/audio` | lettore delle registrazioni (`Range`) | CallRecordings: Lettura |
| `GET /{tenant}/recordings/{id}/download` | link «Scarica» delle registrazioni | CallRecordings: Lettura |
| `GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio` | lettore dei messaggi | Voicemail: Elenco + PersonalData: Lettura |
| `GET /{tenant}/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/download` | link «Scarica» dei messaggi | Voicemail: Elenco + PersonalData: Lettura |

Comportamento identico a oggi (multipart, 413, `Range`, audit con l'utente, 403 senza
`PersonalData`), test `ui_recordings` e `ui_voicemail` invariati; il test d'inventario delle
`PanelRoute` (pezzo 2) prova che esistono e rifiutano un Bearer valido (401). Il codice comune
(lettura degli intervalli, risposta dell'audio) sta in un modulo usato da `panel_files.rs` e
dalla v1 **[scelta del redattore]**.

## 17. Mappa riassuntiva

66 rotte vecchie: 60 tolte, 6 rotte interne del pannello; 64 rotte v1.

| Famiglia | Rotte vecchie tolte | Rotte del pannello | Rotte v1 |
|---|---|---|---|
| Audio (§7) | 5 | 2 | 7 |
| IVR (§8) | 5 | 0 | 5 |
| Ring group (§9) | 5 | 0 | 5 |
| Paging (§10) | 5 | 0 | 5 |
| Parcheggio (§11) | 6 | 0 | 6 |
| Conferenze (§12) | 12 | 0 | 12 |
| Caselle vocali (§13) | 6 | 2 | 7 |
| Registrazioni (§14) | 5 | 2 | 7 |
| Code (§15) | 11 | 0 | 10 |

## 18. Errori

La tabella del §16 della spec di 7a vale com'è, con in più:

| Caso | Stato e codice |
|---|---|
| Audio dei messaggi senza `PersonalData: Lettura` | 403 `forbidden` |
| File oltre il limite | 413 `validation` su `file` |
| File di tipo diverso o che non si decodifica | 422 `validation` su `file`, testo nostro |
| Slot occupati tolti, audio, IVR, ring group, coda o lotto usati | 409 `in_use` con `users` |
| Riga del messaggio cambiata nel frattempo | 409 `conflict` |
| `Range` fuori dal file | 416 (senza corpo, come oggi) |
| ARI o AstDB non raggiungibili (comandi, operatori, viste dal vivo) | 503 `unavailable` |

## 19. Permessi e audit

### 19.1 Permessi

Stessi moduli e livelli di oggi (tabelle §7-§15). Tutti i moduli di 7b si concedono alle
applicazioni (`grantable_to_applications`); `CallRecordings` e `PersonalData` li concede solo
l'amministratore della piattaforma (decisione 9 della scomposizione), quindi un'applicazione
legge registrazioni e audio dei messaggi solo se la piattaforma lo ha deciso. Ogni rotta ha la
sua `PermissionDeclaration` con il percorso v1 (`inventory::submit!`, Ruling P5 di 7a).

### 19.2 Audit

Ogni scrittura e ogni comando riusciti dalla v1 scrivono una voce con `services::config_audit`
(attore `V1Caller::audit_name()`), chiamato dal handler dopo il servizio; errore dell'audit nel
log, risposta invariata (come 7a). Varianti nuove di `ConfigAction`, tutte aggiunte dal Task 1
del piano:

| Azione | Soggetto |
|---|---|
| `sound.create`, `sound.update`, `sound.upload`, `sound.delete` | nome |
| `ivr.create`, `ivr.update`, `ivr.delete` | nome |
| `ring_group.create`, `ring_group.update`, `ring_group.delete` | nome |
| `page_group.create`, `page_group.update`, `page_group.delete` | nome |
| `parking_lot.create`, `parking_lot.update`, `parking_lot.delete` | nome |
| `conference_room.create`, `.update`, `.delete`, `.lock`, `.unlock`, `.end` | numero |
| `conference_room.mute`, `.unmute`, `.kick` | `<sala> ← <canale>` (mai il chiamante) |
| `voicemail_box.update` | numero (mai PIN né email) |
| `voicemail.message_move`, `voicemail.message_delete` | casella (mai il chiamante) |
| `queue.create`, `queue.update`, `queue.delete` | numero |
| `queue.agent_login`, `.agent_logout`, `.agent_pause`, `.agent_resume` | `<coda> ← <interno>` |
| `settings.recordings` | nomi dei campi cambiati |

Restano dei servizi, con l'attore della credenziale: `voicemail.download`, `recording.download`,
`recording.delete` (stringhe di `services::audit`). `voicemail.listen` e `recording.listen`
restano solo per le rotte del pannello.

## 20. Reload di Asterisk

Come il §18 della spec di 7a: ogni scrittura passa dal servizio che rigenera, al più una
rigenerazione per richiesta (contatore dei reload nei test), risposta che non aspetta il
reload. Non rigenerano, come oggi: comandi di conferenza, operatori delle code, spostamento e
cancellazione dei messaggi, cancellazione delle registrazioni, impostazioni delle registrazioni
senza cambio dell'audio. Un `PATCH` della coda che toglie operatori li fa uscire nella stessa
richiesta, come `update_queue_settings`.

## 21. OpenAPI e inventario

- Moduli nuovi in `api_v1/`: `sounds.rs`, `ivrs.rs`, `ring_groups.rs`, `paging.rs`,
  `parking.rs`, `conferences.rs`, `voicemail.rs`, `recordings.rs`, `queues.rs`, ciascuno con
  `ROUTES` e `Doc`, aggiunti ad `all_routes()` e a `openapi()` dal Task 1 (moduli vuoti), così i
  task paralleli non toccano `mod.rs`.
- `ToSchema` dietro la feature `openapi` sui tipi di dominio che i corpi usano e non l'hanno
  ancora (`RingStrategy`, `RingMember`, `PageMode`, `AutoAnswer`, `ParkTimeout`, `ParkState`,
  `Role` delle conferenze, `ConferenceRoomView`, `QueueStrategy`, `MusicOnHold`, `SoundOrigin`,
  `VoicemailFallbacks`, `Language`, `RecordingOrigin` e quanto la ricognizione trova), tutto nel
  Task 1. `Folder` e `Greetings` stanno nel server (`voicemail::spool`): derive diretta.
- Il body grezzo dei file si documenta con `request_body(content_type = …)` e risposte
  `content_type = "audio/wav"` (precedente: `contacts/import` ed `export`).
- Test d'inventario nuovo `api_v1_call_apps_inventory.rs`: `old_call_apps_routes_gone` (le 60
  rotte tolte, con valori concreti, contro `app_router` con la sessione dell'amministratore: mai
  2xx, mai JSON); `panel_routes_stay` (le 6 del §16 rispondono con la sessione e danno 401 con un
  Bearer); `no_old_tenant_config_declarations` (nessuna `PermissionDeclaration` `/{tenant}/…`
  delle famiglie di 7a e 7b salvo le 6 rotte del pannello).
- `api_v1_config_inventory.rs` (7a): l'elenco dei percorsi «riservati a 7b» diventa un controllo
  positivo (le due rotte v1 esistono, le due vecchie no); `api_v1_settings.rs`: l'asserzione che
  `/api/v1/settings/recordings` non è nel documento si rovescia.

## 22. Pannello e TUI

Non cambiano. Verificato nel codice il 2026-12-12: pagine e server function di audio, IVR, ring
group, paging, parcheggio, conferenze, caselle, registrazioni e code (`ui_call_apps.rs`,
`ui_extensions_queues.rs`, `ui_voicemail.rs`, `ui_recordings.rs`, …) chiamano `services::*`; i
soli percorsi REST nel codice del pannello sono le sei rotte del §16, che restano; la TUI passa
per `tui_channel` e gli `ui_*`. Le funzioni di servizio usate da pannello e TUI non cambiano firma
né comportamento: le funzioni nuove (`patch`, `locate`, `search`, `patch_box`) stanno accanto.

## 23. Servizi

Funzioni nuove accanto a quelle di oggi; le regole restano dove sono:
- `sounds::patch(state, ctx, name, SoundPatch)`;
- `ivrs::patch`, `ring_groups::patch`, `paging::patch`, `parking::patch`, `conferences::patch`,
  ciascuna con il suo `…Patch` (campi `Option`, `Option<Option<_>>` per i facoltativi): legge
  il documento, unisce, valida con il dominio, scrive e rigenera una volta;
- `queues::patch(state, ctx, number, QueuePatch) -> Result<QueueSettings, ServiceError>` sopra
  `update_queue_settings` (la v1 ne fa `QueueView` col numero);
- `voicemail::patch_box`, `voicemail::locate`;
- `recordings::search(state, ctx, filter, PageRequest, numbers_visible) -> Page<RecordingView>`
  con `recording::search_after` nel dominio;
- `config_audit::ConfigAction`: le varianti del §19.2.

## 24. Test Rust da convertire

| File | Cosa usa oggi | Asserzioni (`grep -c assert`, 2026-12-12) | Conversione |
|---|---|---|---|
| `call_apps_api.rs` | router di audio, IVR, ring group, code | 143 | v1 |
| `call_services_api.rs` | router di paging e parcheggio | 127 | v1 |
| `conferences_api.rs` | conferenze e casella vocale | 81 | v1 |
| `queues.rs` | router delle code | 21 | v1 |
| `recordings_api.rs` | registrazioni (con ascolto e download), conferenze e code | 100 | v1; ascolto e download restano sulle rotte del pannello |
| `voicemail_api.rs` | casella dell'interno, caselle, messaggi, audio | 129 | v1; ascolto e download del pannello restano |
| `telephony_end_to_end.rs` | router delle code | 15 | v1 |
| `api_v1_config_inventory.rs` | percorsi riservati a 7b | 9 | controllo positivo (§21) |
| `api_v1_settings.rs` | assenza di `/settings/recordings` | 124 | asserzione rovesciata |

Regole della conversione: quelle del §22 della spec di 7a; numero di asserzioni per file almeno
quello della linea di base, salvo i casi annotati con il motivo. `ui_*` e `tui_channel` non si
toccano.

## 25. Sezioni end-to-end e demo da convertire

### 25.1 Sezioni

| Sezione | Righe grezze | Risorse |
|---|---|---|
| 16d | 2 | nessuna: pagine del pannello `/admin/queues` (falsi positivi del grep, restano) |
| 16f | 2 | code |
| 16i | 28 | audio, code, ring group, IVR |
| 16j | 15 | parcheggio, paging |
| 16k | 33 | conferenze, caselle e messaggi vocali, IVR, ring group, audio |
| 16l | 53 | registrazioni, impostazioni delle registrazioni, code, conferenze, ring group, audio |
| 16n | 6 | audio e PIN della casella (backup) |
| 16p | 4 | parcheggio (due blocchi della sezione) |
| 16u | 3 | ring group |
| f4d | 1 | casella vocale |
| f4f | 11 | code, ring group, casella vocale |

Il Task 1 rifà il conteggio per chiamate (lezione di 7a: le righe grezze contano anche testi e
commenti) e trova le funzioni d'aiuto dell'intestazione che usano percorsi di 7b. In più:
- f4a: il filtro dei prefissi del confronto esatto delle rotte dell'OpenAPI aggiunge i prefissi
  di 7b (`/api/v1/sounds`, `/api/v1/ivrs`, `/api/v1/ring-groups`, `/api/v1/page-groups`,
  `/api/v1/parking-lots`, `/api/v1/conference-rooms`, `/api/v1/voicemail-boxes`,
  `/api/v1/recordings`, `/api/v1/queues`);
- f4g: il confronto **esatto** delle 66 rotte di 7a filtra per prefissi che comprendono
  `/api/v1/extensions/{number}/voicemail` e `/api/v1/settings/recordings*`: va escluso quel
  sottoinsieme, o la f4g diventa rossa al merge di 7b;
- f4g, caso 1: le rotte vecchie di 7a provate restano; nessuna rotta di 7b si aggiunge lì.

Regole del §23.2 della spec di 7a, più: form delle code → JSON con `members` lista; `PUT
…/settings` della coda → `PATCH` della coda; `PUT` di IVR, ring group, paging, parcheggio,
conferenza, casella → `PATCH` con **tutti** i campi che il corpo di oggi mandava e quelli che
oggi prendevano il predefinito per assenza, espliciti; multipart dell'audio → `POST` JSON più
`PUT …/file` grezzo; messaggi indicati con `{id}`; elenco delle registrazioni con `items` e
`next_cursor` invece di `recordings`/`has_more`, date RFC 3339; `DELETE` della coda 204; comandi
204; `…/settings/recordings` con `dry_run` → `GET …/retention-preview`. I link del pannello
provati dalle sezioni (ascolto e download) restano com'erano.

### 25.2 Dipendenze delle sezioni

Ogni sezione convertita deve girare con `E2E_SECTIONS` ridotto: il Task 1 cerca le risorse di 7b
preparate da sezioni non dichiarate in `deps` di `e2e_select` (lezione di 7a: `[16g]=16f`,
`[16l]=16i`, `[16n]=16k` trovate tardi) e il piano le dichiara.

### 25.3 Demo

`packaging/dev/demo-provision.sh`: 9 chiamate di 7b (7 `seed_one`: coda 800, audio
`benvenuto` multipart, ring group `commerciale`, IVR `menu`, lotto `principale`, paging `tutti`,
sala 850; 2 `seed_put`: `…/queues/800/settings`, casella di 101). Passano a `seed_one_v1` e
`seed_put_v1` (`PATCH`); l'audio con `POST` JSON più `PUT …/file` grezzo. Dopo 7b `api`,
`seed_one` e `seed_put` non hanno più chiamate nella demo e si tolgono. Prova su una demo usa e
getta con un nome diverso da `yggdrasil-demo*` (lezione di 7a), seminata due volte.

## 26. Prova end-to-end: sezione f4h

Su debian-12 e alpine-3.22, dopo la `f4g` e prima della 17, con `[f4h]=16c` in `e2e_select`
(trunk `prov` approvato e operatore SIPp). Valori liberi nell'intero script il 2026-12-12
(verificati con grep): interni **182** e **184**, porte **5125-5128**, ring group **731**, IVR
**732**, paging **733**, lotto **735** con slot **736-737**, coda **831**, sala **862**; prefisso
`f4h` libero. Nomi: applicazioni `f4h-app` (`Sounds`, `Ivr`, `RingGroups`, `Paging`, `Parking`,
`Conferences`, `Queues`, `Voicemail`: Scrittura; `Extensions`: Scrittura; `Routes`: Scrittura;
`CallRecordings`: Lettura e `PersonalData`: Lettura concessi dalla piattaforma) e `f4h-lettore`
(`Queues: Elenco`, `Voicemail: Elenco`); audio `f4hbenvenuto`, IVR `f4hivr`, ring group `f4hrg`,
paging `f4hpage`, lotto `f4hlotto`, coda 831, sala 862, rotta in entrata `f4hin` con un DID libero
scelto dal Task 1.

1. **Contratto**: l'OpenAPI ha le 64 rotte del §17 (confronto esatto sui prefissi di 7b più le
   due rotte di 7b sotto prefissi di 7a); con `f4h-lettore` `GET /api/v1/queues` 200 e `POST`
   403; senza credenziale 401; una rotta vecchia per famiglia (`/acme/sounds`, `/acme/ivrs`,
   `/acme/ring-groups`, `/acme/page-groups`, `/acme/parking-lots`, `/acme/conference-rooms`,
   `/acme/voicemail-boxes`, `/acme/recordings`, `/acme/queues`,
   `/acme/extensions/101/voicemail`, `/acme/settings/recordings`) non dà più un 2xx né JSON.
2. **Audio dal token**: `POST /api/v1/sounds` `f4hbenvenuto` 201 in attesa; `PUT …/file` con un
   WAV generato nella prova → 200 con `duration_ms` > 0; `GET …/file` è un WAV; un file di
   testo è 422 su `file` senza testo di libreria; un corpo oltre il limite 413.
3. **Coda e operatori**: coda 831 con 182 e 184 (`POST` con `members` lista), `PATCH` con
   `join_sound: "f4hbenvenuto"`, `agent_ring_s` e `max_wait_s` in una richiesta (200, poi
   `reload_ok_since`); un `PATCH` con `display_name` nuovo e `on_timeout` verso una destinazione
   inesistente è 422 e la coda resta com'era; `POST …/agents/184/pause` 204 e `…/live` mostra 184
   in pausa; `resume` 204.
4. **Ring group e IVR**: ring group 731 con 182, IVR 732 con benvenuto `f4hbenvenuto`, tasto 1 →
   coda 831, tasto 2 → ring group; `f4hin` (DID → IVR) con la rotta in entrata di 7a; una chiamata
   dall'operatore SIPp sul DID con DTMF 1 arriva a 182 (UAS sulla porta della prova).
5. **Parcheggio e paging**: lotto `f4hlotto` creato, `PATCH` con `slot_count` 2, `…/live` vuoto;
   paging `f4hpage` con 182 e 184, `PATCH members: ["182"]`, il dialplan generato ha un solo
   membro.
6. **Conferenza**: sala 862 con `user_pin` (risposta con `user_pin_set: true`, mai il PIN);
   `PATCH {"user_pin": null}` → `user_pin_set: false`; `POST …/lock` senza nessuno in sala: il
   risultato di oggi (204 o 404) fissato dal Task 1; il PIN non compare nel log né nell'audit.
7. **Casella vocale**: `PATCH /api/v1/extensions/182/voicemail` con `enabled`, `pin` e `email`
   → 200 con `pin_set: true`, gli altri campi invariati; un messaggio lasciato da una chiamata
   dell'operatore su 182 occupato; `GET …/voicemail-boxes/182/messages` con `f4h-lettore` ha il
   numero censurato, con `f4h-app` completo; `GET …/messages/{id}/audio` con `f4h-lettore` 403,
   con `f4h-app` 200 e voce `voicemail.download` con attore `applicazione:<id>`; `PATCH` della
   cartella e `DELETE` 204.
8. **Registrazioni**: la coda 831 con `record` acceso; dopo una chiamata risposta, `GET
   /api/v1/recordings?extension=182&limit=1` ha la registrazione con `started_at` RFC 3339;
   `…/audio` con `Range: bytes=0-43` 206; `GET /api/v1/settings/recordings/retention-preview`
   200; `DELETE` 204 e voce `recording.delete`.
9. **Pannello**: con la sessione di acme il link di download di una registrazione e il lettore di
   un messaggio (rotte del §16) rispondono come prima; con il token di `f4h-app` le stesse rotte
   danno 401.
10. **Tenant**: `Yggdrasil-Tenant: beta` col token di acme 403 `tenant_mismatch`; con la sessione
    di beta la coda 831 non esiste (404).
11. **Audit e riservatezza**: voci `sound.upload`, `queue.update`, `queue.agent_pause`,
    `ivr.create`, `conference_room.update`, `voicemail_box.update`, `voicemail.message_delete`
    con l'attore giusto; PIN di sala e di casella, numero del chiamante del messaggio e testo
    delle librerie assenti dal log del servizio e dall'audit.
12. **Pulizia** in ordine inverso alle dipendenze (rotta in entrata, IVR, ring group, coda,
    paging, lotto, sala, audio, casella, interni), ognuna con il suo `check` di 204, così una
    sezione rilanciata riparte pulita.

## 27. Documenti

README (sezione API: applicazioni di chiamata, file in v1 come corpo grezzo, comandi 204,
registrazioni a cursore, rotte interne del pannello; elenco delle rotte vecchie tolte; la REST di
configurazione non c'è più), packaging/README (`f4h`, conversioni, demo), JOURNAL, STATE
(prossima azione: pezzo 8), roadmap (Fase 4: pezzo 7 chiuso), scomposizione (nota datata: 7b
chiuso).

## 28. Lasciato a chi costruisce

Disposizione interna dei moduli `api_v1/*`, nomi delle strutture dei corpi, ordine dei campi
nelle risposte, testi esatti dei messaggi nuovi, nomi dei test non elencati nel piano, forma
degli aiuti della shell, modulo comune per le risposte audio.

## 29. Approcci considerati

### 29.1 File nella v1

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | multipart come oggi | pannello e v1 uguali | rompe «solo JSON», client generati scomodi |
| **B** | metadati in JSON, file come corpo grezzo con `Content-Type` | un client lo manda con una riga; precedente in `contacts/import` | due richieste per un audio con file |
| C | file in base64 dentro il JSON | una richiesta | +33% di peso, limite di 10 MiB e oltre in memoria |

Scelta: **B**.

### 29.2 Indirizzo dei messaggi vocali

| | Cosa | Contro |
|---|---|---|
| A | `{folder}/{index}/{id}` come oggi | l'indice cambia a ogni rinumerazione; tre segmenti per un solo oggetto |
| **B** | `{id}` stabile, il servizio trova la riga | una lettura in più delle cartelle per ogni azione |

Scelta: **B**.

### 29.3 Rotte che il browser apre

| | Cosa | Contro |
|---|---|---|
| A | il pannello passa alla v1 con la sessione | cambia il pannello (anti-obiettivo), `Range` e multipart da portare in v1 |
| **B** | restano rotte interne del pannello in `panel_files.rs`, la v1 ha le sue | sei rotte con due superfici |

Scelta: **B** (convenzione della scomposizione, precedente del pezzo 2).

## 30. Scelte prese in autonomia

1. Ruling: le sei rotte che il browser del pannello apre (audio della libreria in lettura e
   caricamento, ascolto e download di registrazioni e messaggi) restano dove sono come rotte
   interne del pannello in `panel_files.rs`, con `PanelRoute` — convenzione della scomposizione e
   precedente del pezzo 2; il pannello non cambia — costo: sei rotte con la sessione accanto alla
   v1 fino a quando il pannello non avrà un altro canale per i file.
2. Ruling: file nella v1 come corpo grezzo con `Content-Type`, metadati in JSON, niente multipart
   — «solo JSON» della scomposizione e precedente di `contacts/import` — costo: un audio con file
   chiede due richieste.
3. Ruling: tipi di risposta v1 propri per tutte le risorse di 7b — `PageGroup` e `ParkingLot`
   escono oggi con `_id`, la conferenza d'archivio ha i PIN, e la review di 7a ha messo nel
   backlog i tipi di servizio usati come risposta — costo: una decina di struct con `From`.
4. Ruling: `PATCH` con liste e oggetti annidati come campi per IVR, ring group, paging,
   parcheggio, conferenze, code e casella; nessuna sotto-risorsa `PUT` in 7b — oggi tutto sta in
   un corpo unico, come classi e orari in 7a — costo: un client che cambia un solo membro manda
   la lista intera.
5. Ruling: `PUT …/settings` della coda confluisce nel `PATCH` della coda, e la risorsa della coda
   ha tutti i campi — è la stessa coda in due forme, e una risorsa a metà obbliga a leggere il
   pannello — costo: risposta dell'elenco più grande.
6. Ruling: PIN di sale e caselle come stringa nel `PATCH` (assente resta, `null` toglie), senza
   la forma `keep`/`set` di oggi — `double_option` è la convenzione della v1 — costo: nessuno,
   nessun client esterno.
7. Ruling: comandi di conferenza e d'operatore con risposta 204 e stato da `…/live` — l'effetto
   su ARI e AstDB arriva dopo la risposta, e una «risorsa» del comando non esiste — costo: un
   client che vuole lo stato fa una lettura in più.
8. Ruling: messaggi vocali indicati solo con l'`id` stabile dello spool, con `voicemail::locate`;
   l'indice non esce — l'indice cambia a ogni rinumerazione e lo spool già agisce per `id` —
   costo: una lettura delle cartelle per azione; due messaggi con la stessa chiave agiscono sulla
   prima copia, come oggi.
9. Ruling: una sola rotta d'audio per messaggi e registrazioni nella v1, con l'audit
   `*.download` — per un programma ascolto e download sono la stessa lettura — costo: l'audit
   della v1 non distingue l'ascolto.
10. Ruling: elenco delle registrazioni con cursore vero nel dominio (`search_after`, chiave
    `started_at` e `_id`), non in memoria — crescono senza limite, e lo storico della v1 fa
    già così — costo: una funzione di dominio nuova accanto a `recordings_page`.
11. Ruling: `used_bytes` nelle impostazioni delle registrazioni, anteprima della conservazione
    come lettura `…/retention-preview` — un elenco a cursore non porta un totale, e un
    `dry_run` in una scrittura confonde permessi e audit — costo: la lettura dell'anteprima
    chiede `CallRecordings: Lettura` invece di `Scrittura` (svela solo un conteggio).
12. Ruling: nella casella vocale il campo assente del `PATCH` resta (oggi il `PUT` accende le
    opzioni assenti) — convenzione della v1 — costo: un client che mandava un `PUT` parziale ora
    deve dire ciò che vuole cambiare.
13. Ruling: un `Content-Type` diverso da `audio/wav` o `audio/mpeg` per il file è 422 su `file`,
    non 415 — nessun codice d'errore nuovo nella v1 — costo: un client che distingue per stato
    il tipo sbagliato dal file rotto non può.
14. Ruling: errori di decodifica, ARI e AstDB con testi nostri e il dettaglio solo nel log —
    lezione della prova SMTP di 7a — costo: diagnosi meno precisa per chi integra.
15. Ruling: f4g e f4a aggiornate nel pezzo (filtri dei prefissi) — le rotte di 7b sotto prefissi
    di 7a romperebbero il confronto esatto della f4g — costo: due sezioni già verdi toccate.
16. Ruling: prova nuova `f4h` con il trunk `prov` della 16c, dipendenza dichiarata `[f4h]=16c` —
    le chiamate vere (IVR, coda, casella, registrazione) servono un trunk approvato — costo: la
    f4h dipende dalla 16c come le altre `f4`.
17. Ruling: la REST di configurazione del tenant è chiusa da 7b, con un test che lo prova
    (`no_old_tenant_config_declarations`) — obiettivo della scomposizione per la fine del pezzo
    7 — costo: un test d'inventario in più da tenere quando il pezzo 8 toglie il router.
