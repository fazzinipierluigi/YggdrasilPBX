# Instradamento dinamico (Fase 5, pezzo 3) — spec

Data: 2026-12-17. Scomposizione: `docs/superpowers/specs/2026-12-16-phase5-decomposition.md`,
«Decisioni dell'utente», «Regole comuni», «Pezzo 3 — Instradamento dinamico» e «Lasciato alle
spec dei pezzi». Pezzo 2: `2026-12-17-phase5-engine-actuators-design.md` (motore, ADR-0007,
§20 «Interfacce per i pezzi 3-6», §27 deviazioni). Pezzo 1: `2026-12-16-phase5-vault-design.md`
(§6, `SecretReferences`). ADR-0005 e ADR-0007 in `docs/progress/DECISIONS.md`. Voci portate dal
JOURNAL («Fase 5, pezzo 2», paragrafo «Pezzo 3»).

Parte da `develop` dopo il commit di questa spec e del suo piano; branch
`feat/phase5-dynamic-routes`. Nessuna ADR nuova: un'**aggiunta del pezzo 3 ad ADR-0007** (§7).
Migrazioni: `TELEPHONY_MIGRATIONS` versione **22** (instradamenti); `HEIMDALL_MIGRATIONS` resta a
1. Seed delle ACL **17**; un modulo RBAC nuovo (`DynamicRoutes`, **27 moduli**, **23
concedibili**); nessun controllo di `check-security` nuovo. Sezione di prova nuova **f5c**.
Conteggio: **7 rotte v1** del tenant, nessuna della piattaforma; ~10 task. Il pezzo non si divide:
la destinazione senza l'esecuzione non si prova end-to-end.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta nostra]** e raccolte in fondo (§22) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

L'esempio dell'utente: «controlla sul CRM se il chiamante è un cattivo pagatore; se sì dirottalo
all'amministrazione, altrimenti lascialo proseguire verso l'interno desiderato». Il motore dei
passi esiste (pezzo 2) ma si raggiunge solo da un numero interno (attuatore). Qui nasce il secondo
dominio di §0.1: una **destinazione** che esegue gli stessi passi e finisce sempre in un'altra
destinazione, usabile ovunque si sceglie dove va una chiamata. Il CRM lento o giù non deve mai
fermare la chiamata: c'è sempre un ripiego.

## 2. Obiettivi

1. Collezione `dynamic_routes` con passi, ripiego obbligatorio, tempo complessivo; tipo nuovo
   `DestinationKind::DynamicRoute` offerto in ogni selettore generico di destinazione (§9).
2. Esecuzione nell'applicazione Stasis `yggdrasil-heimdall` già esistente, con lo stesso ritorno
   al dialplan degli attuatori; ogni uscita anomala (errore, limite, server fermo, ramo senza
   destinazione) porta al ripiego.
3. Controllo dei riferimenti: un instradamento usato non si cancella; catene senza giri e con una
   profondità massima.
4. Le tre voci portate dal pezzo 2: `CONTEXT` dallo `StasisStart`, attuatori (e instradamenti)
   nelle scelte delle rotte in entrata, sessione che ammette i due tipi di flusso.
5. Registro, mascheramento, `used_by` del portafoglio e regola `Vault: Scrittura` come il pezzo 2.
6. Modulo `DynamicRoutes`, v1, pannello, TUI, audit; avviso di sola lettura nella UI (decisione 2).
7. Prova end-to-end f5c del cattivo pagatore con un CRM di prova.

## 3. Non obiettivi (questo pezzo)

- Passo Script (pezzo 4); il suo `destinations` dichiarato vale anche qui senza altro lavoro.
- Esecuzione di prova senza chiamata (come Ruling 27 del pezzo 2; backlog della Fase 11).
- Instradamento dinamico come passo del follow-me (§9, Ruling 9).
- Instradamento dinamico «a metà coda» (Fase 7).
- Vincolo di sola lettura imposto dal codice (decisione 2: solo convenzione e avviso).

## 4. Anti-obiettivi

- Un'entità unica per attuatori e instradamenti (§0.1): collezione, pagina, modulo, sezione v1,
  schermata TUI e capitolo di documentazione propri. Condividono solo passi, motore, editor e
  registro.
- Una chiamata in entrata persa o ferma perché il CRM non risponde, il server è fermo, il limite di
  concorrenza è pieno o un ramo finisce senza destinazione: in tutti questi casi la chiamata va al
  ripiego.
- Un giro fra instradamenti (A → B → A) o una catena che tiene il chiamante per minuti.
- Il valore di un segreto fuori dalla richiesta in uscita (regole del pezzo 2 invariate).

## 5. Stato attuale

- Motore `yggdrasil-heimdall` con `Mode::Actuator` (`compile.rs:24`), `RunEnd` (`engine.rs:40`),
  limiti (`limits.rs`), registro `flow_runs` con `FlowRef { kind, id: ObjectId, number, name }`
  (`runs.rs:57`), permessi di concorrenza 20 per tenant e 200 per la piattaforma
  (`concurrency.rs:47`, un solo contatore per tenant).
- Attuatori: `telephony/actuator.rs`, dialplan in `config_gen_apps.rs:656`
  (`actuator_dialplan`: `s`, `g…`, `err`, `T`, `i`), costanti in `config_gen_actuators.rs`
  (`FLOWS_APP`, `ACTUATOR_ARG`, `ENTRY_TIMEOUT_S`, `entry_steps`), nomi `g…` in
  `heimdall/exten.rs`.
- Sessione `server/flows/session.rs`: solo attuatori (`admit` rifiuta ogni `kind` diverso da
  `actuator`, `session.rs:260`); `CONTEXT` e `CHANNEL(state)` letti con due `get_variable`
  (`session.rs:76`, `:162`). `StasisEvent::Start { channel, args }` non porta il context
  (`yggdrasil-ari/src/stasis.rs:28`), anche se lo `StasisStart` di Asterisk lo contiene
  (`AriChannel::dialplan`, `client.rs:77`).
- Riferimenti: `references.rs` (`Ref`, `target_of`, `collect_uses`, `call_steps`,
  `would_cycle`, `reject_cycle`), chiamato da attuatori, IVR, code, follow-me e ring group.
- `SecretReferences` implementato da `services::actuators::ActuatorSecretReferences` (solo
  attuatori); v1 `in_use` con `users`.
- Rotte in entrata del pannello e della TUI: `InboundFormOptions` (`ui/src/server/routes.rs:401`)
  senza caselle, sale né attuatori (testo libero, pezzo 2 §27).
- Moduli RBAC 26 (22 concedibili), seed 16, `TELEPHONY_MIGRATIONS` 21, `HEIMDALL_MIGRATIONS` 1,
  controlli di sicurezza fino al 18, prove end-to-end fino a f5b.

## 6. Dove sta il codice

| Crate | Contenuto |
|---|---|
| `yggdrasil-wire` | `DestinationKind::DynamicRoute`; modulo `dynamic_routes` con i tipi di vista (come `actuators.rs`); `ActuatorLimits` riusato con l'alias `FlowLimits`. |
| `yggdrasil-heimdall` | `Mode::DynamicRoute`; funzione pura `open_ends(&[Step]) -> Vec<String>` (§8.3); `MAX_DYNAMIC_ROUTES_PER_TENANT`, `MAX_DYNAMIC_CHAIN`, `MAX_ROUTE_RUNS_PER_TENANT`; limitatore per tipo di flusso (§12). |
| `yggdrasil-telephony` | `dynamic_route.rs` come `actuator.rs` (collezione, CRUD, controlli, riferimenti); `config_gen_dynamic_routes.rs` (costanti e nome del context); composizione del context in `config_gen_apps.rs` (`dynamic_route_dialplan`); `Ref::DynamicRoute` e controllo delle catene in `references.rs`. |
| `yggdrasil-ari` | `StasisEvent::Start` con `context` e `state` (§10.1). |
| `yggdrasil-server` | `flows/session.rs` rifatta per due tipi di flusso; `services/dynamic_routes.rs`; `api_v1/dynamic_routes.rs`; `ui_dynamic_routes.rs`; `tui_channel/dynamic_routes.rs`; `FlowSecretReferences` al posto di `ActuatorSecretReferences`. |
| `yggdrasil-ui`, `yggdrasil-tui` | editor dei passi estratto in un componente comune ai due domini (§17, §18); pagine e schermate nuove. |

## 7. Aggiunta del pezzo 3 ad ADR-0007

Testo da aggiungere in fondo ad ADR-0007 nel primo task del piano, come paragrafo
«**Pezzo 3 — instradamento dinamico**». Non cambia nessuna decisione del pezzo 2: la applica a un
secondo tipo di flusso.

- **Argomenti**: `Stasis(yggdrasil-heimdall,route,{slug},{id})`, con `id` l'`ObjectId`
  dell'instradamento (come scritto nell'ADR). Il registro usa `flow.kind = "dynamic_route"`
  **[scelta nostra]** (Ruling 1): l'argomento corto resta quello dell'ADR, il tipo del registro
  quello delle collezioni e della v1.
- **Context** `tenant-{slug}-dyn_{nome}` (`context_name` se lungo), con gli stessi exten del
  pezzo 2: `s` (`hop_guard`, azzera `YGG_FLOW_HANDLED`, `TIMEOUT(absolute)=3`, `Stasis()`, i due
  `GotoIf` verso `err`), un `g…` per destinazione distinta dei `goto` (stesso
  `heimdall::exten::goto_exten`), `T` e `i` verso `err`.
- **`err` è il ripiego** **[scelta nostra]** (Ruling 2): azzera `TIMEOUT(absolute)` e contiene i
  passi di `AppTargets::steps` verso la destinazione di ripiego (classe esterna compresa), invece
  dell'audio d'errore dell'attuatore. Così ogni uscita anomala già prevista da ADR-0007 (server
  non connesso, server fermo 3 s, canale lasciato senza `continue`, rete di sicurezza scaduta,
  `continue` verso un exten sparito, riconciliazione dei canali orfani) porta al ripiego senza una
  riga di codice in più nel server.
- **Fine della sequenza senza `goto`** (Mode::DynamicRoute): il server fa `continue` verso `err`,
  cioè il ripiego. Errore senza `on_error`, `timed_out`, `rejected`: `err`. Passo `hangup`: il
  server chiude il canale (come l'attuatore).
- **Spento**: `s` contiene solo `Goto(err,1)`: la chiamata va al ripiego senza entrare in Stasis.
- **Ingresso**: ogni destinazione `dynamic_route` fa `Goto(tenant-{slug}-dyn_{nome},s,1)`.
  Nessun numero interno: l'instradamento dinamico è una destinazione, non un interno.
- **Ammissione**: il context del canale viene dallo `StasisStart` (§10.1) e deve essere quello
  dell'instradamento degli argomenti; altrimenti `leave_in_place` come oggi.

## 8. Modello

### 8.1 Risorsa

| Campo | Tipo | Note |
|---|---|---|
| `id` | ObjectId | identificatore della v1 e del registro |
| `name` | identificatore | `validate_identifier` (ASCII, cifre, `_`, 1-64), non `new`; unico nel tenant; **non modificabile** **[scelta nostra]** (Ruling 3); è il `number` delle destinazioni `dynamic_route` e il nome del context |
| `description` | stringa 0-500 | |
| `enabled` | bool | spento: ripiego immediato, senza Stasis |
| `fallback` | `Destination` | **obbligatoria**; qualunque tipo offerto dai selettori generici, compreso un altro instradamento dinamico (§11) |
| `external_class` | classe o `null` | obbligatoria se un `goto` o il ripiego portano a `external` |
| `limits.total_s` | intero | predefinito 120, 10-900 (`TOTAL_S` del pezzo 2) |
| `steps` | lista di `Step` | 1-100 passi, stesse regole del pezzo 2 (§8-§12 di quella spec) |
| `created_at`, `updated_at` | RFC 3339 | |
| `problems` | lista | solo nel dettaglio: segreti mancanti o non decifrabili (come gli attuatori) |
| `open_ends` | lista di percorsi | solo nel dettaglio e nella risposta di `POST`/`PATCH`: i punti in cui la sequenza finisce senza `goto` né `hangup` (§8.3) |

Nessun `allowed_extensions` (non ha numero) e nessun `error_sound` (l'errore è il ripiego).

### 8.2 Passi

Stesso tipo `Step`, stessa validazione, stessi limiti, modelli, condizioni, rete in uscita,
segreti e tempi del pezzo 2 (decisione 2: un solo repertorio). `compile(&steps,
Mode::DynamicRoute)` valida come `Mode::Actuator`; la modalità cambia solo il significato della
fine (§8.3). Il pezzo 2 aveva previsto `Mode::DynamicRoute { fallback }` (§20 di quella spec):
**il ripiego non entra nel motore** **[scelta nostra]** (Ruling 2), perché lo raggiunge il
dialplan (`err`); il motore restituisce `RunEnd::Completed` e la sessione decide.

### 8.3 Fine di una sequenza e rami senza destinazione

- Regola della scomposizione: ogni ramo deve finire con «Vai a destinazione»; un ramo che finisce
  senza porta al ripiego.
- **Non è un 422** **[scelta nostra]** (Ruling 4): una sequenza con rami aperti si salva (il
  ripiego è definito, quindi la chiamata non si perde); `open_ends` li elenca e pannello e TUI li
  mostrano come avviso. Un 422 costringerebbe a scrivere `goto` uguali al ripiego in ogni ramo.
- `open_ends(steps)`: la lista «termina» se il suo ultimo passo è `goto` o `hangup`, oppure è un
  `if` in cui `then` ed `else` terminano entrambi. Altrimenti si annota il percorso della lista
  che cade in fondo (`""` per la lista principale, `"2.then"`, `"2.else"` per un ramo; un ramo
  vuoto conta come aperto). `on_error` non termina mai la sequenza (si prosegue dopo il passo), ma
  un `goto` dentro `on_error` termina: non serve annotarlo.
- **`hangup` nell'instradamento dinamico** (decisione 2: ammesso, per convenzione)
  **[scelta nostra]** (Ruling 5): passo terminale come `goto`, utile per respingere un chiamante
  in lista nera; il registro dice `hangup`. Non è un ramo aperto. L'editor lo offre con la nota
  «Chiude la chiamata senza destinazione» (§17).

### 8.4 Variabili

Come il pezzo 2, con `flow.kind = dynamic_route`, `flow.name` = nome, `flow.number` vuoto.
`call.dialed` resta `CALLERID(dnid)`: per una rotta in entrata è il DID, che è ciò che serve per
scegliere l'interno desiderato.

## 9. Dove si sceglie una destinazione

Elenco completo, ricavato dal codice di `develop` (d3daed7). «Sì» = `dynamic_route` ammesso.

| # | Dove | Campo (file:riga) | Passo per i giri | Ammesso |
|---|---|---|---|---|
| 1 | Rotta in entrata, destinazione principale | `InboundRoute.destination` (`telephony/src/route.rs:286`; v1 `api_v1/call_routes.rs:403`, `:416`) | ingresso (non è un nodo) | sì |
| 2 | Rotta in entrata, regole orarie (condizioni orarie) | `InboundRule.destination` (`route.rs:132`) | ingresso | sì |
| 3 | IVR, opzioni dei tasti | `Ivr.options` (`ivr.rs:58`) | scelta del chiamante | sì |
| 4 | IVR, nessuna scelta | `Ivr.no_input` (`ivr.rs:64`) | automatico | sì |
| 5 | IVR, scelta non valida | `Ivr.invalid` (`ivr.rs:72`) | scelta del chiamante | sì |
| 6 | Ring group, nessuna risposta | `RingGroup.no_answer` (`ring_group.rs:71`) | automatico | sì |
| 7 | Coda, uscite | `on_timeout`, `on_full`, `on_no_agents` (`queue.rs:149`, `:155`, `:159`) | automatico | sì |
| 8 | Lotto di parcheggio, ripiego allo scadere | `ParkingLot.fallback` (`parking.rs:66`) | non è un nodo | sì |
| 9 | Filtro segretaria, nessuna risposta | `FilterExit::Destination` (`secretary_filter.rs:60`) | non è un nodo | sì |
| 10 | Passo «Vai a destinazione» di un attuatore | `GotoStep.destination` (`wire/src/flow.rs:293`) | automatico | sì |
| 11 | Passo «Vai a destinazione» di un instradamento dinamico | idem | automatico | sì (catene, §11) |
| 12 | Ripiego di un instradamento dinamico | `DynamicRoute.fallback` (nuovo) | automatico | sì (catene, §11) |
| 13 | Passi del follow-me | `FollowMeStep.destination` (`follow_me.rs:56`), tipi ristretti a interno, esterno, ring group, coda (`follow_me.rs:152`) | automatico | **no** **[scelta nostra]** (Ruling 9): sono gambe da far squillare, non instradamenti; si ottiene lo stesso con un ring group o una coda finale |
| 14 | Script (pezzo 4), `destinations` dichiarate | futuro | automatico | sì, senza lavoro in più |

Non sono destinazioni: l'interno non ha un'uscita generica per «nessuna risposta» (solo
`vm_on_no_answer`, `extension.rs:149`; l'uscita configurabile è il filtro segretaria o il
follow-me); gli orari (`schedule.rs`) non hanno destinazioni (le regole orarie stanno nella rotta
in entrata, riga 2).

Punti del codice che il tipo nuovo tocca (ogni `match` esaustivo li fa trovare al compilatore):

- `wire/src/destination.rs:21` (`DestinationKind`), `:45` (`as_storage_str`), test
  `destination_json_unchanged`;
- `telephony/src/route.rs:222` (`validate_destination`: identificatore), `:565`
  (`ensure_destination_exists`: `find_dynamic_route_by_name`);
- `telephony/src/references.rs:34` (`Ref::DynamicRoute`), `:84` (`is_call_step`), `:94`
  (`target_of`), `:144` (`collect_uses`), `:288` (`call_steps`);
- `telephony/src/config_gen_apps.rs:263` (`destination_goto`), `:484` (`exists`), `:577`
  (`steps`, ramo generico); `config_gen.rs:2041` (`InboundTargets::steps`, come `Actuator`);
- `server/src/ui_call_apps.rs:123`, `:159` (valori del modulo), `:200` (`choices`);
  `server/src/ui_routes.rs:185`, `:236` (`DestinationType`), `:485` (`inbound_route_options`);
  `server/src/services/mod.rs:369` (`destination_blockers`, generico);
- `ui/src/server/routes.rs:275` (`DestinationType::ALL`, valore, etichetta «Instradamento
  dinamico», `href` verso `/{t}/admin/dynamic-routes/{nome}`), `ui/src/server/call_apps.rs:15`
  (`DestinationChoices.dynamic_routes`, con `DynamicRoutes: Elenco`), `ui/src/pages/destination.rs:26`,
  `ui/src/pages/inbound_routes.rs:85` (permesso per tipo), `:470`;
- `tui/src/ui/destination.rs:83`, `tui/src/ui/inbound_routes.rs`, `tui/src/ui/route_rules.rs`.

**Scelte delle rotte in entrata** (voce portata dal pezzo 2) **[scelta nostra]** (Ruling 10):
`InboundFormOptions` perde gli elenchi propri (`extensions`, `queues`, `ivrs`, `ring_groups`,
`sounds`, `classes`) e porta `trunks` più un `choices: DestinationChoices` costruito da
`ui_call_apps::choices`, lo stesso degli altri moduli. Attuatori, instradamenti, caselle e sale
diventano scelte vere (fine del testo libero del pezzo 2 §27); pannello e TUI usano il selettore
condiviso anche qui.

## 10. Esecuzione

### 10.1 `StasisStart` con il context

`StasisEvent::Start { channel, args, context: Option<String>, state: Option<String> }`, presi da
`channel.dialplan.context` e `channel.state` dello `StasisStart` **[scelta nostra]** (Ruling 6).
La sessione non chiama più `get_variable("CONTEXT")` né `get_variable("CHANNEL(state)")`: due
richieste ARI in meno nei 3 s di `s`. Gli altri consumatori di `Start` (chiamate, servizi,
registratore) usano `..` e non cambiano comportamento. `leave_from_channel` (canale entrato con un
trasferimento) continua a leggere `CONTEXT` via ARI: lo `StasisStart` con `replace_channel` porta
anch'esso il canale, ma resta fuori da questo pezzo.

### 10.2 Sessione per due tipi di flusso

`admit` legge `args[0]`: `actuator` → attuatore per `ObjectId`; `route` → instradamento per
`ObjectId`; altro → `leave_in_place`. Ne esce un `Admitted` con i soli dati comuni:

```
struct Admitted { slug, db, flow: FlowRef, context: String /* atteso */, enabled,
                  steps, mode: Mode, total_s, kind: FlowKind /* Actuator | DynamicRoute */ }
```

Il resto della sessione (controllo del context, spento → `err`, permesso, rete di sicurezza,
`ring`, variabili, documento, motore, uscita) è uno solo. Differenze per tipo, in una sola
funzione `leave`:

| Fine | Attuatore | Instradamento dinamico |
|---|---|---|
| `Completed` | riaggancio | `err` (ripiego), `fallback: true` |
| `Hangup` | riaggancio | riaggancio |
| `Goto` raggiungibile | `continue` verso `g…` | idem |
| `Goto` non raggiungibile, `Failed`, `TimedOut`, `rejected` | `err` (audio d'errore) | `err` (ripiego), `fallback: true` |
| `CallerHangup` | niente | niente |

### 10.3 Registro

`flow_runs` invariato salvo due campi **[scelta nostra]** (Ruling 7): `fallback: bool`
(`#[serde(default)]`, vero quando la chiamata è uscita da `err` di un instradamento) e, in quel
caso, `destination` = copia del ripiego letto all'ammissione. Gli esiti restano quelli del pezzo
2: un ramo aperto è `completed` con `fallback: true`. Il commento di `FlowRef::kind`
(`runs.rs:58`, «`route`») si corregge in `dynamic_route`. Mascheramento, `PersonalData`, corpi,
URL senza query, TTL 7 giorni e indici invariati (l'indice su `flow.kind`, `flow.id` copre già il
nuovo tipo: nessuna migrazione di heimdall).

### 10.4 Volume

Un instradamento su una rotta in entrata produce un documento per chiamata: con 5000 chiamate al
giorno, 35 000 documenti nella finestra di 7 giorni, accettabile. Nessun campionamento.

## 11. Riferimenti, giri e catene

- **Chi cita un instradamento** (rotte in entrata e regole, IVR, ring group, code, lotti, filtri,
  attuatori, altri instradamenti) ne blocca la cancellazione: 409 `in_use` con `users` (forma di
  oggi, `["inbound_route principale", "ivr menu"]`), testo `Ref` `dynamic_route <nome>`. Pannello e
  TUI leggono l'elenco, come per `SecretInUse`.
- **Cosa cita un instradamento**: destinazioni dei `goto`, ripiego, audio (`play`,
  `read_digits.prompt`), classe esterna; segreti tramite `SecretReferences` (§13).
- **Nodo del percorso**: `Ref::DynamicRoute` è un `is_call_step`; tutti i `goto` e il ripiego
  sono passi automatici (come l'attuatore, Ruling 26 del pezzo 2). `reject_cycle` rifiuta A → B →
  A, A → IVR (nessuna scelta) → A, A → attuatore → A, e A con ripiego A.
- **Catene** **[scelta nostra]** (Ruling 8): al più `MAX_DYNAMIC_CHAIN` = **3** instradamenti
  dinamici su un percorso di passi automatici (qualunque nodo in mezzo). Ogni instradamento ha il
  suo tempo complessivo e la sua rete di sicurezza: tre da 120 s tengono già un chiamante 6
  minuti nel caso peggiore. Il controllo sta in `references.rs` accanto al giro: dopo aver
  applicato la modifica al grafo (come `would_cycle`) si calcola, per ogni nodo, il massimo
  numero di instradamenti su un cammino che lo attraversa (grafo senza giri: visita in profondità
  con memo). Oltre 3: errore `TelephonyError::ChainTooLong(percorso)` → 409 `chain_too_long` con
  il percorso nel messaggio e in `users`. `reject_cycle` diventa `check_call_graph` (giro e
  catena) e la chiamano tutti i suoi chiamanti di oggi (`actuator.rs:290`, `ivr.rs:192`,
  `queue.rs:365`, `follow_me.rs:215`, `ring_group.rs:176`) più gli instradamenti: anche una
  modifica di un IVR in mezzo può allungare una catena.
- A tempo di chiamata restano `hop_guard` (`MAX_HOPS` 20) nell'exten `s` e la rete di sicurezza
  di ogni instradamento.
- Passi scelti dal chiamante (opzioni e «non valida» dell'IVR) non contano né per i giri né per
  le catene, come oggi.

## 12. Limiti e tempi

| Limite | Valore |
|---|---|
| Passi, profondità, condizioni, HTTP, modelli, variabili | come il pezzo 2 (§11 di quella spec) |
| Tempo di un passo esterno | predefinito 5 s, 1-30 s |
| Tempo complessivo (`limits.total_s`) | predefinito 120 s, 10-900 s |
| Instradamenti per tenant | **200** (`MAX_DYNAMIC_ROUTES_PER_TENANT`) |
| Catena di instradamenti | **3** (§11) |
| Esecuzioni contemporanee di instradamenti | **50 per tenant**; attuatori restano 20 per tenant; **200 per la piattaforma in comune** |

**Concorrenza separata per tipo, piattaforma in comune** **[scelta nostra]** (Ruling 11):
`Limiter::try_acquire(tenant, kind)` tiene un contatore per (tenant, tipo) e uno solo di
piattaforma. Un instradamento sta sul percorso di ogni chiamata in entrata e un'ondata di
chiamate non deve togliere posto al cancello; oltre il limite l'instradamento va al ripiego
(`rejected`, `fallback: true`), quindi la chiamata prosegue comunque. 50 perché una sequenza di
solo HTTP dura meno di un secondo: 50 permessi coprono un trunk molto carico. Il tetto di
piattaforma resta l'unico vincolo sulle risorse del processo.

**Tempi del caso tipico** (cattivo pagatore, CRM lento con `timeout_s` 2): ingresso in Stasis,
`ring`, HTTP che scade a 2 s, `on_error` assente → `failed` → ripiego; il chiamante sente lo
squillo per circa 2 s in più del normale. Con un CRM giù (connessione rifiutata) il ripiego è
immediato.

## 13. Portafoglio e permessi dei segreti

- `FlowSecretReferences` sostituisce `ActuatorSecretReferences` (`tenant.rs:179`, `main.rs:578`):
  legge attuatori e instradamenti e restituisce `Reference { kind: "dynamic_route", id, name:
  <nome> }` per i secondi. Pannello (`ui/src/vault.rs:156`, etichetta «Instradamento dinamico
  {nome}») e TUI la mostrano nell'elenco «usato da».
- Scrivere o cambiare un passo con `auth` richiede **`Vault: Scrittura`** anche qui (regola del
  pezzo 2, §15 di quella spec): 403 altrimenti, in v1, pannello e TUI. `Vault: Elenco` serve a
  elencare le credenziali nel selettore. Un `PATCH` senza `steps` non chiede nulla del portafoglio.
- Nell'instradamento dinamico il rischio è più alto che nell'attuatore: la richiesta parte a
  ogni chiamata in entrata, anche da numeri sconosciuti. Il valore resta nella sola richiesta; il
  legame segreto-origini ammesse resta nel backlog del pezzo 4.

## 14. Chi può: modulo `DynamicRoutes`

- `Module::DynamicRoutes` («Instradamenti dinamici»: «Destinazioni che decidono dove va la
  chiamata con una sequenza di passi: chiamate HTTP, condizioni, audio, cifre»), ultimo in
  `Module::ALL`. `Elenco` vede nomi e stato; `Lettura` dettaglio, passi e registro; `Scrittura`
  crea, modifica, cancella.
- **Seed 17**: `DynamicRoutes: Scrittura` al ruolo `tenant-admin`.
- Concedibile ad applicazioni e token personali, come `Actuators`: **27 moduli, 23
  concedibili** (aggiornare i test di `module.rs` e `grants.rs`, la f4b e il conteggio della
  pagina dei ruoli).
- Scegliere un instradamento in un altro modulo (rotta, IVR, …) richiede il permesso di
  scrittura di quel modulo; l'elenco degli instradamenti nel selettore compare solo con
  `DynamicRoutes: Elenco` (altrimenti il nome si scrive, come per gli altri tipi).
- Registro: `DynamicRoutes: Lettura`; numeri, URL, corpi e valori solo con `PersonalData:
  Lettura` (come il pezzo 2).

## 15. Modello dati e migrazioni

Collezione del tenant **`dynamic_routes`** (proprietario telephony):

```
{ _id: ObjectId, name, description, enabled, fallback: Destination, external_class,
  limits: { total_s }, steps: [ … ], created_at, updated_at }
```

- `TELEPHONY_MIGRATIONS` versione **22**: indice unico su `name`; `down` lo toglie.
- Nessuna migrazione di heimdall (§10.3) né di documenti esistenti (`dynamic_route` è un valore
  nuovo di `DestinationKind`; `fallback` di `flow_runs` ha `default`).
- Seed ACL **17** (§14).
- Backup: `dynamic_routes` in `TENANT_INCLUDED` (`server/src/backup/catalog.rs:43`); il
  ripristino rigenera il dialplan.

## 16. Rotte v1

| # | Metodo | Percorso | Permesso | Audit |
|---|---|---|---|---|
| 1 | GET | `/api/v1/dynamic-routes` | DynamicRoutes: Elenco | — |
| 2 | POST | `/api/v1/dynamic-routes` | DynamicRoutes: Scrittura | `dynamic_route.create` |
| 3 | GET | `/api/v1/dynamic-routes/{id}` | DynamicRoutes: Lettura | — |
| 4 | PATCH | `/api/v1/dynamic-routes/{id}` | DynamicRoutes: Scrittura | `dynamic_route.update` |
| 5 | DELETE | `/api/v1/dynamic-routes/{id}` | DynamicRoutes: Scrittura | `dynamic_route.delete` |
| 6 | GET | `/api/v1/dynamic-routes/{id}/runs` | DynamicRoutes: Lettura | — |
| 7 | GET | `/api/v1/dynamic-routes/{id}/runs/{run_id}` | DynamicRoutes: Lettura | — |

- `{id}` è l'`ObjectId`, come gli attuatori **[scelta nostra]** (Ruling 3): il registro e gli
  argomenti di Stasis lo usano; il nome resta l'identità delle destinazioni.
- Elenco a cursore, filtri `q` (nome o descrizione) ed `enabled`; senza `steps`, `problems`,
  `open_ends`. Registro come gli attuatori (filtri `outcome`, `since`; filtro nuovo `fallback`).
- `PATCH`: `description`, `enabled`, `fallback`, `external_class`, `limits`, `steps` (lista
  intera). `name` rifiutato (422 `field`).
- Risposte: 200, 201 (`Location`), 204, 400, 401, 403, 404, 409 (`conflict` per il nome,
  `in_use`, `limit_reached`, `cycle`, `chain_too_long`), 413, 422 (`rows` per i passi con il
  percorso `steps.…`; `field: "fallback"` per il ripiego), 429.
- OpenAPI: tag `dynamic-routes` con la descrizione del dominio (destinazione, ripiego, regola
  di sola lettura per convenzione, rami aperti, catene, limiti, registro) e un rimando ai passi
  del tag `actuators`; schemi `DynamicRouteBody`, `DynamicRouteDetailBody`, `NewDynamicRouteBody`,
  `DynamicRoutePatchBody`; `FlowRunBody`/`FlowRunDetailBody` riusati con `fallback`;
  `DestinationKind` con `dynamic_route`. Gli inventari esistenti coprono le rotte nuove.
- Audit: soggetto `<nome>`; `update` con i campi cambiati (`steps` come «passi», mai il
  contenuto). Le esecuzioni non vanno nell'audit.

## 17. Pannello (solo componenti e blocchi rust-ui)

- Gruppo «Automazioni»: voce **«Instradamenti dinamici»** (`/:tenant/admin/dynamic-routes`), con
  `DynamicRoutes: Elenco`, dopo «Attuatori».
- **Elenco**: come gli attuatori (`PageHeader` con «Nuovo instradamento», `ListGrid` con nome,
  stato `Badge`, ripiego in testo, numero di passi, ultimo esito; azioni a icone; `AlertDialog`
  di cancellazione con l'elenco `in_use`; `Empty`).
- **Pagina** (`/:tenant/admin/dynamic-routes/:id`, anche `new` e il nome, risolto dal server come
  il numero degli attuatori): `Tabs` «Passi», «Impostazioni», «Esecuzioni».
  - «Impostazioni»: nome (solo in creazione), descrizione, `Switch` attivo, **ripiego** col
    selettore di destinazione condiviso (obbligatorio), `Select` classe esterna, tempo
    complessivo.
  - «Passi»: **lo stesso editor** degli attuatori, estratto da `pages/actuator_steps.rs` in un
    componente comune (`pages/flow_steps.rs`) che riceve le scelte, la funzione di salvataggio e
    la modalità **[scelta nostra]** (Ruling 12). In modalità instradamento: `Alert` di avviso in
    cima (§17.1, sempre visibile, non chiudibile); `Alert` dei rami aperti con i percorsi tradotti
    («Passo 3 → Altrimenti: finisce senza destinazione, la chiamata va al ripiego») e bordo
    d'avviso sulla `Card` dell'ultimo passo di quel ramo; `Badge` «Scrive?» sulle `Card` dei passi
    `http` con metodo diverso da `GET`/`HEAD`; il passo «Riaggancia» nel `DropdownMenu` con la
    descrizione «Chiude la chiamata senza destinazione».
  - «Esecuzioni»: come gli attuatori, con una colonna «Ripiego» (`Badge` «Sì») e la
    destinazione finale nel `Sheet`.
- Il selettore delle destinazioni offre «Instradamento dinamico» ovunque nella tabella del §9
  (righe 1-12), rotte in entrata comprese (Ruling 10).
- Testi in `yggdrasil-ui/src/dynamic_routes.rs`; server function in `ui_dynamic_routes.rs`,
  dichiarate come le altre (`ui_routes_declared`).

### 17.1 Testo dell'avviso (decisione 2)

Titolo: **«Solo per decidere dove va la chiamata»**. Testo:

> Un instradamento dinamico sceglie una destinazione: i suoi passi devono **leggere**, non
> cambiare niente nei sistemi esterni. Per aprire un cancello, creare una pratica o mandare una
> notifica usa un attuatore. Il centralino non lo impedisce: una richiesta `POST` che serve solo a
> cercare va bene, ma ricorda che parte **a ogni chiamata in arrivo**, anche da numeri
> sconosciuti. Ogni ramo deve finire con «Vai a destinazione»; un ramo che finisce senza manda la
> chiamata alla destinazione di ripiego, come un errore o un servizio esterno che non risponde.

La TUI mostra lo stesso testo in un riquadro in cima all'editor; la v1 lo riporta nella
descrizione del tag.

## 18. TUI

Schermata «Instradamenti dinamici» accanto ad «Attuatori»: elenco; dettaglio con impostazioni,
ripiego, passi ad albero, `problems` e `open_ends`; creazione e modifica delle impostazioni col
selettore di destinazione condiviso per il ripiego; **lo stesso editor ad albero** degli
attuatori, estratto da `tui/src/ui/actuator_steps.rs` in un modulo comune con la modalità
(avviso del §17.1, rami aperti segnati con `!` e una riga in fondo, metodo non di lettura
segnato); cancellazione con conferma ed elenco `in_use`; registro e dettaglio di
un'esecuzione. Operazioni nuove in `protocol.rs`: `DynamicRoutesList`, `DynamicRouteGet`,
`DynamicRouteCreate`, `DynamicRouteUpdate`, `DynamicRouteDelete`, `DynamicRouteRunsList`,
`DynamicRouteRunGet` (conteggio di `op_name_is_the_wire_tag_for_every_variant` +7; il test che
filtra i nomi `actuator*` a `protocol.rs:3137` ne riceve uno gemello). Rotte in entrata e regole
orarie usano `InboundFormOptions.choices` (Ruling 10).

## 19. Log e sicurezza

- Log come il pezzo 2: a fine esecuzione `info` con tenant, tipo, id, esito, `fallback`,
  durata, numero di passi; mai numeri, valori, corpi, query, segreti. I messaggi della sessione
  perdono il prefisso «attuatori:» in favore di «flussi:» con il tipo nel campo `kind`.
- Nessun controllo di `check-security` nuovo **[scelta nostra]** (Ruling 13): i rischi nuovi
  (catene, rami aperti) sono rifiutati o segnalati in scrittura; i segreti sono coperti dal 18.

## 20. Prove

### 20.1 Test Rust

- **wire**: JSON di `dynamic_route` in `destination_json_unchanged`; vista del dettaglio.
- **heimdall**: `open_ends` (lista che finisce con `goto`/`hangup`; `if` con un ramo aperto; ramo
  vuoto; `on_error` con `goto` che non termina la lista; annidamenti a 5 livelli; percorsi
  esatti); `goto_exten` di una destinazione `dynamic_route` (valore fissato a mano);
  limitatore per tipo (50 instradamenti non tolgono posto agli attuatori; tetto di piattaforma
  comune; rilascio su drop e panic).
- **telephony**: CRUD, nome non valido, `new`, doppio (409), 200 (409 `limit_reached`), ripiego
  obbligatorio e inesistente (422 `fallback`), classe esterna richiesta dal ripiego; dialplan
  (`s` con `route,{slug},{id}`, `g…` uno per destinazione distinta, `err` = passi del ripiego con
  `RESET_TIMEOUT` per primo, `T`/`i`, spento = `Goto(err,1)`, `hop_guard` con `dynamic_route`,
  ripiego cancellato a mano → riaggancio con `warn`); `destination_goto` e `InboundTargets::steps`
  verso il context; `in_use` dagli 11 luoghi del §9 che lo ammettono; giri A → A, A → B → A, A →
  IVR (nessuna scelta) → A, A ripiego A, attuatore → A → attuatore; catena di 3 ammessa, di 4
  rifiutata salvando l'ultimo instradamento **e** salvando un IVR in mezzo; opzione di IVR (scelta
  del chiamante) che non conta; follow-me che rifiuta `dynamic_route`.
- **ari**: `StasisStart` con `dialplan.context` e `state` in `Start`; senza `dialplan` → `None`.
- **server, servizio e v1** (Mongo del pool): le 7 rotte; 403 senza modulo e con `auth` senza
  `Vault: Scrittura`; 422 con `rows`; `name` non modificabile; `open_ends` nella risposta;
  `in_use` con `users`; `chain_too_long`; OpenAPI; vault: segreto usato da un instradamento →
  409 con `dynamic_route <nome>`; inventario dei moduli (27, 23 concedibili, seed 17).
- **server, applicazione Stasis** con ARI finto (`tests/it/flows_app.rs`): `route` ammesso;
  context dello `StasisStart` diverso → `leave_in_place`, nessun documento; nessuna
  `get_variable` di `CONTEXT` e `CHANNEL(state)` all'ingresso; fine senza `goto` → `continue`
  verso `err` con `fallback: true`; `failed`, `timed_out`, `rejected` → `err`; `hangup` →
  riaggancio; rete di sicurezza azzerata prima di ogni `continue`; riconciliazione di un canale
  orfano di un instradamento → `err`.
- **UI/TUI**: rendering dell'avviso e dei rami aperti; `InboundFormOptions.choices` con
  attuatori e instradamenti solo coi permessi; etichetta «Instradamento dinamico» nel vault.
- **Log**: esecuzione di un instradamento con marcatore di segreto e numero di prova assenti dal
  log catturato a livello `trace` (assert positivo sulla cattura).
- **Backup**: `dynamic_routes` incluso.

### 20.2 Prova end-to-end: sezione f5c

In `packaging/test/in-container-test.sh`, dipendenze come la f5b (`[f5c]=16c`, gira dopo la f5b,
usa gli aiuti di f4a, f5a, 16b, 16c, 16i, 16m, 16n). Dati verificati liberi nell'intero script
dal piano (nomi `f5c*`, interni, DID, porte). `whreceiver.py` riceve i percorsi del CRM di prova:
`/f5c/crm/<numero>` risponde `{"moroso": true}` se `<numero>` è il numero «moroso» scritto in un
file della sezione, `{"moroso": false}` altrimenti; `/f5c/slow/<numero>` risponde dopo 10 s.
Il trunk prov chiama con due CallerID (moroso e buono), come la 16k.

1. Piattaforma: rete di `SIPP_ALT_IP` aperta al tenant; segreto `token` `f5c-crm` con
   valore marcatore; interni A (amministrazione) e B (interno desiderato), una coda `f5c-coda`
   con B come operatore; audio `f5c_attesa`.
2. `POST /api/v1/dynamic-routes` `f5c_moroso`: `http GET` verso
   `http://<alt>/f5c/crm/{{caller.number}}` con `bearer` `f5c-crm`, `timeout_s: 2`, `extract`
   di `/moroso`; `if eq true` → `goto extension A` altrimenti `goto queue f5c-coda`; ripiego
   `extension B`; 201 con `open_ends` vuoto. Una variante con `else` vuoto → 201 con
   `open_ends: ["0.else"]` (o il percorso giusto). 422 con `rows` per un URL rotto; 422 `fallback`
   per un ripiego inesistente; 403 con `auth` senza `Vault: Scrittura`.
3. Rotta in entrata sul DID `f5c` verso `dynamic_route f5c_moroso` (v1 e scelta vera dalle
   opzioni del modulo del pannello: `inbound_route_options` elenca l'instradamento).
4. Chiamata dal numero moroso: il ricevitore vede `Authorization: Bearer <marcatore>` e il
   percorso col numero; squilla A; nessuna risposta prima dello squillo di A (il chiamante
   riceve 180, non 200: risposta pigra); registro `goto`, ramo `then`, `fallback: false`.
5. Chiamata dal numero buono: entra in `f5c-coda` (B squilla, chiamata in `yggdrasil-calls`).
6. CRM lento (URL `/f5c/slow/…` con `PATCH`): B squilla entro 4 s dall'INVITE; registro
   `failed`, codice `timeout`, `fallback: true`, durata del passo fra 2 e 3 s.
7. CRM giù (ricevitore fermo): B squilla entro 2 s; `failed` `network`, `fallback: true`.
8. Limite complessivo: passo `wait 30` con `total_s: 10` → B squilla entro 11 s; `timed_out`.
9. Ramo aperto: la variante con `else` vuoto e chiamata dal numero buono → B (ripiego),
   `completed`, `fallback: true`.
10. Spento: `enabled: false` → B squilla subito, nessuna richiesta al CRM, nessun documento.
11. Server fermo (`systemctl stop` del servizio con Asterisk vivo, come la f5b caso 15): `T` dopo
    3 s → B; riavvio e chiamata riuscita.
12. Cancellazione rifiutata: `DELETE` dell'instradamento usato dalla rotta → 409 `in_use` con
    `users` contenente `inbound_route …`; `DELETE` del segreto → 409 con `dynamic_route
    f5c_moroso`; `DELETE` dell'interno A → 409.
13. Giri e catene: `f5c_b` con `goto dynamic_route f5c_moroso` e `PATCH` di `f5c_moroso` con
    ripiego `f5c_b` → 409 `cycle`; catena `f5c_c1` → `f5c_c2` → `f5c_c3` ammessa, `f5c_c4` che
    punta a `f5c_c1` → 409 `chain_too_long`.
14. Permessi: utente senza modulo → 403 su tutte le rotte e voce di menu assente; `Lettura` senza
    `PersonalData` → registro con numeri mascherati e URL, corpi e valori `null`; applicazione con
    `DynamicRoutes: Elenco` vede l'elenco e non il dettaglio.
15. Il marcatore non compare: risposte v1 della sezione, giornale del servizio, audit,
    `mongoexport` di `dynamic_routes` e `flow_runs`.
16. Backup: `dynamic_routes` presente; ripristino e nuova chiamata dal numero moroso verso A.
17. Pulizia (rotta, instradamenti, coda, interni, audio, segreto, rete, ricevitore).

## 21. Review Focus

Input che più probabilmente fanno male:

- **Ogni uscita anomala porta al ripiego**: `err` del context di un instradamento senza audio
  d'errore; `Completed` mappato su `err` e non sul riaggancio (lo sbaglio più facile del refactor
  della sessione); `T`, `i`, `STASISSTATUS=FAILED`, `YGG_FLOW_HANDLED` vuoto, riconciliazione.
- `TIMEOUT(absolute)` azzerato per primo in `err` e in ogni `g…` anche nel context nuovo (un
  ripiego verso una coda verrebbe chiuso dalla rete di sicurezza).
- Context dallo `StasisStart`: `None` (evento senza `dialplan`) non deve passare il controllo;
  canale `;2` di una consultazione (porta il context del `Goto`, come nel pezzo 2).
- Controllo delle catene chiamato da **ogni** scrittore di un nodo, non solo dagli
  instradamenti; percorsi senza giri ma lunghi attraverso IVR e code.
- `open_ends` corretto con `if` annidati, rami vuoti, `on_error`, ultimo passo `if` con un solo
  ramo terminale.
- Limitatore per tipo: un `Permit` rilasciato nel contatore giusto; tetto di piattaforma comune.
- `InboundFormOptions` rifatto: una destinazione di tipo non elencato non si riscrive
  (`full_editor` falso) come oggi.
- Nome identificatore come `number` di `Destination` e nome di context: lunghezza
  (`context_name`), maiuscole, `new`.
- `FlowSecretReferences`: un segreto usato da un instradamento non si cancella; `Vault:
  Scrittura` anche per un `PATCH` di `steps` che aggiunge un `auth`.

## 22. Ruling

1. Ruling: argomento Stasis `route` come scritto in ADR-0007, `flow.kind = "dynamic_route"` nel
   registro, nella v1 e nei riferimenti del portafoglio — l'ADR resta valida senza correzioni e i
   nomi pubblici sono quelli della collezione — costo: due nomi per lo stesso tipo (uno solo
   interno al dialplan).
2. Ruling: il ripiego sta nell'exten `err` del dialplan, non nel motore — tutti i ripieghi di
   ADR-0007 (server assente, fermo, caduto, orfani) lo raggiungono senza codice nuovo — costo:
   `Mode::DynamicRoute` del §20 del pezzo 2 perde il campo `fallback`.
3. Ruling: `_id` ObjectId per v1, registro e Stasis; `name` identificatore unico e non
   modificabile per destinazioni e context — come IVR (nome) e attuatori (id) insieme; il
   registro non mescola un instradamento ricreato con lo stesso nome — costo: rinominare =
   ricreare e ripuntare i riferimenti.
4. Ruling: un ramo senza destinazione non è un 422 ma un avviso (`open_ends`) e a tempo di
   chiamata va al ripiego — la regola della scomposizione dice già cosa succede, e costringere a
   ripetere il ripiego in ogni ramo è rumore — costo: un ramo dimenticato si vede solo
   dall'avviso e dal registro (`fallback: true`).
5. Ruling: `hangup` ammesso e terminale nell'instradamento dinamico — decisione 2 (stesso
   repertorio) e caso reale (lista nera) — costo: un instradamento può chiudere chiamate senza
   destinazione; il registro lo dice.
6. Ruling: `context` e `state` portati da `StasisEvent::Start` — tolgono due richieste ARI dalla
   finestra di 3 s e chiudono la voce del pezzo 2 — costo: un campo in più in un tipo usato da
   cinque consumatori (con `..`).
7. Ruling: `fallback: bool` e destinazione di ripiego nel documento di `flow_runs`, esiti
   invariati — il registro dice dove è andata la chiamata senza moltiplicare gli esiti — costo:
   un filtro in più nella v1.
8. Ruling: al più 3 instradamenti su un cammino di passi automatici, controllo in ogni scrittura
   di un nodo — limita il tempo di attesa nel caso peggiore (3 × `total_s`) e la richiesta a più
   CRM per chiamata — costo: una catena legittima di 4 va appiattita in un instradamento.
9. Ruling: niente instradamento dinamico nei passi del follow-me — sono gambe da far squillare
   con tempi propri; l'instradamento si mette prima (rotta) o dopo (ring group, coda) — costo:
   nessuno noto.
10. Ruling: `InboundFormOptions` porta `DestinationChoices` dal costruttore comune — chiude il
    testo libero di attuatori, caselle e sale nelle rotte in entrata e toglie un secondo
    costruttore — costo: refactor di pannello e TUI delle rotte (stessi test di forma).
11. Ruling: concorrenza 50 per tenant per gli instradamenti, 20 per gli attuatori, 200 per la
    piattaforma in comune — l'instradamento sta su ogni chiamata in entrata e non deve togliere
    posto al cancello; oltre il limite la chiamata va al ripiego e non si perde — costo: oltre 50
    chiamate contemporanee in instradamento il controllo sul CRM salta (registro `rejected`).
12. Ruling: un solo editor dei passi (pannello e TUI) parametrizzato dalla modalità — decisione 3
    e §0.1 (domini distinti, componenti condivisi) — costo: refactor di `actuator_steps` in
    entrambe le interfacce, coperto dai test di rendering esistenti.
13. Ruling: nessun controllo di `check-security` nuovo — catene e giri sono rifiutati in
    scrittura, i rami aperti hanno un avviso, i segreti sono del controllo 18 — costo: nessun
    riepilogo di piattaforma degli instradamenti con rami aperti.
14. Ruling: limite di 200 instradamenti per tenant — come gli attuatori — costo: cambiarlo
    richiede una versione.

## 23. Lasciato a chi costruisce

- Nomi interni di `Admitted`, `FlowKind`, del componente comune dell'editor e dei suoi parametri.
- Forma esatta del percorso di `open_ends` per la lista principale e testo dei messaggi.
- Posizione della voce nella TUI; ordine delle colonne dell'elenco.
- Formato del file dei numeri morosi del ricevitore di prova.

## 24. Backlog della Fase 11 (nato da questa spec)

- Esecuzione di prova di un instradamento con un numero chiamante finto (senza chiamata): un
  passo di sola lettura la renderebbe sicura, ma la regola è solo una convenzione.
- `leave_from_channel` con il context dello `StasisStart` di trasferimento (§10.1).
- Campionamento o conservazione più breve dei registri degli instradamenti molto chiamati.
- Riepilogo di piattaforma degli instradamenti con rami aperti o ripiego verso un altro
  instradamento.
- Instradamento dinamico come passo finale del follow-me, se un caso reale lo chiede.
- Codice v1 dedicato per l'`auth` senza `Vault: Scrittura` (già nel backlog del pezzo 2, vale
  anche qui).
