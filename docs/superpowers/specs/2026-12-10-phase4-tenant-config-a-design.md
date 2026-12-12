# Migrazione della configurazione del tenant, parte a (Fase 4, pezzo 7a) — spec

Data: 2026-12-10. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 7 — Migrazione della configurazione del tenant», con le «Convenzioni della v1» e le
«Regole comuni a tutti i pezzi». Parte da `develop` dopo il merge del pezzo 6 (`d5ddd01`) e i
commit di questa spec e del suo piano; branch `feat/phase4-tenant-config-a`. Sezione di prova
nuova **f4g**. Nessuna migrazione di dati, nessun seed delle ACL, nessun modulo RBAC nuovo.

Il pezzo 7 si divide in due spec e due piani (decisione presa prima di questa spec):
- **7a** (questa): interni (con postazioni condivise, follow-me, filtro segretaria, PIN, legame con
  l'utente), trunk, rotte in entrata e in uscita, classi di servizio, orari, impostazioni del
  tenant (generali, SMTP, modello dell'email);
- **7b** (dopo il merge di 7a): audio, IVR, ring group, parcheggio, paging, voicemail, conferenze,
  registrazioni, e le code (§27, Ruling 1).

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
progettista, segnate **[scelta mia]** e raccolte in fondo nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

La scomposizione ha scelto l'approccio C: la v1 sostituisce la REST di oggi pezzo per pezzo, e
alla fine della fase ogni rotta di gestione sta sotto `/api/v1/`. I pezzi 1-6 hanno portato nella
v1 utenti, ruoli, applicazioni, rubrica, storico, chiamate attive, comandi ed eventi. La
configurazione telefonica del tenant (interni, trunk, rotte, classi, orari, impostazioni) è
ancora sulla REST di oggi: form urlencoded, `PUT` che azzerano i campi assenti, elenchi senza
paginazione, errori in tre forme diverse, nessuna descrizione OpenAPI e nessun ingresso Bearer.
Un integratore non può creare un interno dal suo gestionale con un token.

Alla fine di 7a uno sviluppatore con un token di un'applicazione che ha `Extensions: Scrittura`,
`Trunks: Scrittura` e `Routes: Scrittura` crea un interno e riceve la password SIP, gli dà una
classe di servizio, crea un trunk, una rotta in uscita e una in entrata con un orario, e la
chiamata passa; tutto in JSON, con l'OpenAPI pubblicata e l'audit con l'applicazione come attore.

## 2. Obiettivi

1. **Rotte v1** per le sei famiglie di risorse di 7a (§7-§14), con le convenzioni della
   scomposizione: JSON, errore unico, `limit` e cursore, `POST` 201, `PATCH` sui campi presenti,
   `DELETE` 204, permesso dichiarato su ogni rotta.
2. **OpenAPI**: ogni rotta nuova con `#[utoipa::path]`, schemi delle risorse e dei corpi, 401,
   403, 404, 409, 422 e 429 documentati; inventario verde (§19).
3. **Permessi** uguali a quelli di oggi per modulo e livello (§17), con test 200/401/403 per ogni
   rotta; le rotte del legame utente-interno solo con la sessione (§7.5).
4. **Audit** di ogni scrittura fatta dalla v1 con l'utente o l'applicazione come attore, mai un
   segreto nell'audit (§17.2).
5. **Reload di Asterisk** come oggi, con al più una rigenerazione per richiesta (§18).
6. **Rotte vecchie tolte**: le 71 rotte di `extensions.rs`, `trunks.rs`, `call_routes.rs`,
   `classes.rs`, `schedules.rs` e `settings.rs` (§15) spariscono con i loro moduli.
7. **Verifiche convertite**: i test Rust (§22), le sezioni end-to-end (§23) e lo script della demo
   (`packaging/dev/demo-provision.sh`) che usavano le rotte vecchie passano alla v1.
8. **Prova end-to-end f4g** (§24) su debian-12 e alpine-3.22.

## 3. Non obiettivi (questo pezzo)

- Le risorse di 7b e le code: restano sulla REST di oggi fino a 7b, comprese le rotte che vivono
  sotto percorsi di 7a: `/{tenant}/extensions/{number}/voicemail` (voicemail) e
  `/{tenant}/settings/recordings` (registrazioni). Nella v1 i percorsi
  `/api/v1/extensions/{number}/voicemail` e `/api/v1/settings/recordings` sono riservati a 7b.
- Approvazione dei trunk per IP (`/platform/...`), telefoni, provisioning, sicurezza, backup:
  pezzo 8.
- Pannello web e TUI: invariati (§20).
- Audit delle scritture di configurazione fatte dal pannello e dalla TUI: oggi non ci sono, e
  restano così (§27, Ruling 7); backlog della Fase 11.
- Un modulo RBAC dedicato alle impostazioni (oggi `Cdr`): backlog (§27, Ruling 8).
- Mascheramento di cellulari e numeri del follow-me per chi non ha `PersonalData` (§27,
  Ruling 9).
- Operazioni che la REST di oggi non ha e il pannello sì, salvo la rigenerazione della password
  SIP (§7.4) e il dettaglio di una postazione (§8), aggiunti perché completano risorse migrate.

## 4. Anti-obiettivi

- Una rotta vecchia che risponde ancora come API dopo il merge, o una rotta v1 senza permesso
  dichiarato, senza descrizione OpenAPI o senza test 401/403.
- Un `PATCH` che cambia un campo assente dal corpo, o che lascia la risorsa scritta a metà
  quando una sua parte non è valida.
- Una password SIP, un PIN, la password di un trunk o dell'SMTP nell'audit, nel log, nel `Debug`
  o in una risposta diversa da quella che li crea (password SIP alla creazione e alla
  rigenerazione).
- Un'applicazione che decide a quale persona appartiene un interno (§7.5).
- Una richiesta v1 che rigenera la configurazione due volte, o che risponde 200 dopo una
  rigenerazione fallita.
- Un test o una sezione end-to-end convertiti che controllano meno di prima: ogni `check` di oggi
  resta, con il percorso, il corpo e il codice della v1.
- Pannello o TUI che cambiano comportamento.

## 5. Stato attuale

- **v1** (pezzi 1-6): `crates/yggdrasil-server/src/api_v1/` con `V1_ROUTES` (lista unica da cui
  nascono router e inventario), `ApiDoc` (`utoipa`), estrattori `V1Tenant { ctx, caller: V1Caller }`
  (sessione o applicazione) e `V1User` (solo sessione, 403 `user_required` per le applicazioni),
  guardia `v1_permission(module, level)`, `V1Json`/`V1Query`, `ListQuery`/`ListResponse`/`Cursor`
  (`page.rs`), `double_option` (`users.rs`: campo assente ≠ `null`), errore unico (`error.rs`,
  `From<ServiceError> for ApiError`), test d'inventario `tests/it/api_v1_inventory.rs`
  (`every_v1_route_is_documented_and_vice_versa`, `every_v1_route_declares_permission`,
  `every_tenant_route_documents_429`, `declared_method_is_the_mounted_one`).
- **Mappatura degli errori di oggi**: `ServiceError::Malformed` → 400 `validation` (lo stato del
  servizio); `ServiceError::Unavailable` → 503 con codice `internal`; `InUse { by }` → 409
  `in_use` con `error.users`; `Duplicate` → 409 `duplicate`; `Modified` → 409 `conflict`. Le
  rotte v1 esistenti non producono `Malformed` né `Unavailable` (la presenza ha il suo
  `presence_unavailable`).
- **REST di oggi da togliere** (71 rotte, tutte con `PermissionDeclaration` e prefisso
  `/{tenant}`, sessione del pannello, form urlencoded salvo dove detto):

  | Modulo del codice | Rotte | Modulo RBAC |
  |---|---|---|
  | `extensions.rs` | 19 interni + 3 postazioni | `Extensions` |
  | `trunks.rs` | 8 | `Trunks` |
  | `call_routes.rs` | 9 in uscita + 1 identità rifiutate + 9 in entrata | `Routes` |
  | `classes.rs` | 5 | `Routes` |
  | `schedules.rs` | 7 | `Routes` |
  | `settings.rs` | 10 | `Cdr` |

  Codici di oggi: `POST` 201; `PUT` 200 senza corpo; `DELETE` 200 (interni, trunk, classi) o 204
  (rotte, orari, SMTP); `Malformed` 400; 409 di un orario in uso con `{"in_use_by": [...]}`.
  Molti `PUT` sono sostituzioni con valori predefiniti per i campi assenti (§23.2).
- **Servizi** (`crates/yggdrasil-server/src/services/`): `extensions` (elenco, dettaglio, crea con
  la cifratura, modifica, cancella, `set_options` che sostituisce tutte le opzioni, PIN,
  `regenerate_sip_password`, legame utente con audit `extension.user_link`/`user_unlink`),
  `follow_me`, `secretary` (`get_for_viewer` maschera i numeri senza `PersonalData`), `hotdesk`,
  `trunks` (crea e modifica con `TrunkTls`, listino, limite, CLI estraneo; la modifica chiede la
  password a ogni salvataggio con registrazione), `routes` (in uscita, in entrata, regole,
  riordino, gruppo «altrimenti», registrazione, classe esterna, identità rifiutate), `classes`,
  `schedules` (con anteprima e festività italiane), `cdr::settings_get`/`settings_update`/
  `set_language`/`set_timezone`, `settings` (SMTP e modello dell'email). Ogni scrittura di
  configurazione chiama `regenerate_and_reload` (§18). Nessuna di queste scritture, salvo il
  legame utente-interno, scrive l'audit.
- **Pannello e TUI** non usano la REST di oggi (verificato nel codice, §20).
- **Test Rust** che usano le rotte vecchie: 14 file di `crates/yggdrasil-server/tests/it/` (§22).
- **End-to-end**: 301 righe di `packaging/test/in-container-test.sh` in 26 sezioni più il
  preambolo usano le rotte di 7a (§23); `packaging/dev/demo-provision.sh` ne usa 18.
- **OpenAPI dei tipi di dominio**: i tipi in uscita e in entrata (`Destination`, `InboundRule`,
  `OutboundRule`, `TrunkGroup`, `RecordOption`, `ScheduleRule`, `TariffLine`, `FollowMeStep`,
  `SecretaryFilter`, `Encryption`, …) stanno in `yggdrasil-telephony`, che non dipende da
  `utoipa`; `utoipa` 5 è già nel `Cargo.lock` (dipendenza del server).

## 6. Regole comuni a tutte le risorse di 7a

### 6.1 Forma

- Percorsi `/api/v1/<risorsa>`, tenant dalla credenziale, `Yggdrasil-Tenant` come nei pezzi
  precedenti.
- Identificatore nel percorso come oggi: `number` per interni e postazioni, `name` per trunk,
  rotte, classi e orari. L'identificatore non cambia mai (nessun rinomina, come oggi).
- I valori dei campi restano quelli del dominio di oggi (per esempio `encryption` =
  `nessuna`/`preferita`/`obbligatoria`, `record_mode` = `none`/`inbound`/`outbound`/`all`): la
  v1 non traduce i valori, li documenta nell'OpenAPI **[scelta mia]**.
- Corpi JSON con `deny_unknown_fields`: un campo sconosciuto è 422 `validation`. JSON rotto 400.
- Mai un segreto in uscita, salvo `sip_password` nelle due risposte del §7.4.

### 6.2 Scrittura

- `POST` crea con i campi della creazione di oggi; risposta 201 con la risorsa (riletta dopo la
  scrittura). I campi che oggi si impostano dopo la creazione (opzioni dell'interno, listino,
  regole, …) si impostano con `PATCH` o con le sotto-risorse **[scelta mia]**: una `POST` che
  accettasse tutto dovrebbe scrivere in più passi; accettare più campi in `POST` in futuro è
  un'aggiunta compatibile.
- `PATCH` cambia solo i campi presenti; `null` toglie un campo facoltativo (`double_option`);
  `{}` è 422 `validation`. Il servizio legge la risorsa, applica i campi, **valida tutto prima
  della prima scrittura**, scrive, e rigenera una volta sola (§18). Risposta 200 con la risorsa.
- **Sotto-risorse**: i campi scalari del padre (limite di canali, CLI estraneo, classe esterna,
  stato «attivo») passano nel `PATCH` del padre o della sotto-risorsa; le liste e gli oggetti
  annidati che oggi si sostituiscono interi (regole, ordine delle regole, gruppo «altrimenti»,
  registrazione, listino, follow-me, filtro segretaria) restano sotto-risorse con `PUT` e la
  stessa forma JSON di oggi **[scelta mia]**. Il `PUT` di una sotto-risorsa risponde 200 con la
  risorsa che la contiene (o con la sotto-risorsa, dove detto).
- `DELETE` 204, anche dove oggi era 200.

### 6.3 Elenchi

- Risposta `{"items": [...], "next_cursor": "..." | null}`, `limit` 1-200 (predefinito 50),
  cursore opaco come negli altri pezzi.
- Gli elenchi di configurazione sono piccoli e i servizi li danno interi: la v1 li filtra e li
  pagina in memoria con un aiuto unico `api_v1::page::paginate` sulla chiave d'ordine
  **[scelta mia]**. Ordine: lo stesso dell'elenco di oggi (§7-§14). Un cursore illeggibile è 400
  `validation` su `cursor`; un cursore leggibile riparte dopo la sua chiave, anche se
  l'elemento non c'è più.
- Filtri come query, testo letto dal handler: un valore non valido è 422 `validation` sul suo
  campo (come la presenza). `q` filtra per sottostringa senza distinguere maiuscole.

### 6.4 Errori

Corpo unico della v1. Due cambi della mappatura comune, validi per tutta la v1 **[scelta mia]**:
- `ServiceError::Malformed` → **422** `validation` con il campo (oggi 400): un identificatore o un
  valore di configurazione sbagliato nel corpo è un errore dei dati come gli altri. La REST di
  oggi, che dava 400, sparisce con 7a e 7b.
- `ServiceError::Unavailable { message }` → **503 `unavailable`** con il messaggio del servizio
  (oggi `internal`): Asterisk non raggiungibile per un'operazione su AstDB, nulla è cambiato.

Tabella completa nel §16.

### 6.5 Permessi e credenziali

Stesso modulo e stesso livello di oggi per ogni operazione (§17.1). Sessione del pannello e token
delle applicazioni, salvo le due rotte del legame utente-interno (§7.5), solo con la sessione.
Tutti i moduli di 7a (`Extensions`, `Trunks`, `Routes`, `Cdr`) si concedono alle applicazioni.

## 7. Interni (`Extensions`)

### 7.1 Rotte

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/extensions` | `GET /api/v1/extensions` | Extensions: Elenco |
| `POST /{t}/extensions` | `POST /api/v1/extensions` | Extensions: Scrittura |
| `GET /{t}/extensions/{number}` | `GET /api/v1/extensions/{number}` | Extensions: Lettura |
| `PUT /{t}/extensions/{number}` | `PATCH /api/v1/extensions/{number}` | Extensions: Scrittura |
| `PUT /{t}/extensions/{number}/options` | `PATCH /api/v1/extensions/{number}` | Extensions: Scrittura |
| `DELETE /{t}/extensions/{number}` | `DELETE /api/v1/extensions/{number}` | Extensions: Scrittura |
| `PUT /{t}/extensions/{number}/pin` | `PUT /api/v1/extensions/{number}/pin` | Extensions: Scrittura |
| `DELETE /{t}/extensions/{number}/pin` | `DELETE /api/v1/extensions/{number}/pin` | Extensions: Scrittura |
| — (solo pannello) | `POST /api/v1/extensions/{number}/sip-password` | Extensions: Scrittura |
| `GET /{t}/extensions/linkable-users` | `GET /api/v1/extensions/linkable-users` | Extensions: Scrittura, solo sessione |
| `PUT /{t}/extensions/{number}/user` | `PUT /api/v1/extensions/{number}/user` | Extensions: Scrittura, solo sessione |
| `GET /{t}/extensions/{number}/follow-me` | `GET /api/v1/extensions/{number}/follow-me` | Extensions: Elenco |
| `GET /{t}/extensions/{number}/follow-me/active` | campo `active` di `GET …/follow-me` | Extensions: Elenco |
| `PUT /{t}/extensions/{number}/follow-me` | `PUT /api/v1/extensions/{number}/follow-me` | Extensions: Scrittura |
| `PUT /{t}/extensions/{number}/follow-me/active` | `PATCH /api/v1/extensions/{number}/follow-me` | Extensions: Scrittura |
| `DELETE /{t}/extensions/{number}/follow-me` | `DELETE /api/v1/extensions/{number}/follow-me` | Extensions: Scrittura |
| `GET /{t}/extensions/{number}/secretary-filter` | `GET /api/v1/extensions/{number}/secretary-filter` | Extensions: Elenco |
| `PUT /{t}/extensions/{number}/secretary-filter` | `PUT /api/v1/extensions/{number}/secretary-filter` | Extensions: Scrittura |
| `PUT /{t}/extensions/{number}/secretary-filter/active` | `PATCH /api/v1/extensions/{number}/secretary-filter` | Extensions: Scrittura |
| `DELETE /{t}/extensions/{number}/secretary-filter` | `DELETE /api/v1/extensions/{number}/secretary-filter` | Extensions: Scrittura |

`linkable-users` non può essere un numero d'interno (`validate_identifier` non ammette `-`): la
rotta fissa non ne nasconde nessuno, come oggi.

### 7.2 Risorsa

`Extension`: `number`, `display_name`, `sip_username`, `outbound_caller_id` (`null` se assente),
`class_of_service` (`null` = tutte le rotte), `max_devices` (1-5), `mobile_number` (`null`),
`hot_desk`, `can_record_sounds`, `record_mode`, `record_on_demand`, `allowed_networks` (lista,
vuota = da ovunque), `has_pin`, `occupant` (solo postazioni: chi la occupa, `null`),
`encryption`. Il dettaglio aggiunge `user` (`{id, username, display_name}` o `null`). Mai la
password SIP né il PIN. `mobile_delay` di oggi non esce **[scelta mia]**: dalla migrazione 8 il
cellulare «dopo N secondi» è un follow-me e il campo è sempre assente.

Elenco: ordine per `number` (come oggi), filtri `q` (numero o nome), `hot_desk` (`true`/`false`),
`class_of_service` (nome; valore vuoto, `?class_of_service=`, = senza classe: un nome
vuoto non è una classe valida, quindi non nasconde nessuna classe).

### 7.3 Corpi

- `POST`: `number` e `display_name` obbligatori, `outbound_caller_id` e `encryption` facoltativi
  (come il form di oggi). Risposta 201: la risorsa più `sip_password`, solo qui.
- `PATCH`: `display_name`, `outbound_caller_id` (`null` toglie), `encryption`,
  `class_of_service` (`null` toglie), `max_devices`, `mobile_number` (`null` toglie; il cellulare
  squilla sempre insieme ai telefoni: il «dopo» è il follow-me), `hot_desk`, `can_record_sounds`,
  `record_mode`, `record_on_demand`, `allowed_networks` (lista di CIDR, al più 20; `[]` = da
  ovunque). Le regole di oggi valgono tutte (cifratura solo con TLS attivo, classe esistente,
  postazione senza utente legato, …). Un `PATCH` che tocca sia i campi della modifica sia le
  opzioni le valida tutte prima di scrivere.
- `PUT …/pin`: `{"pin": "…"}`, regole del PIN di oggi; risposta 200 con la risorsa (`has_pin`
  vero). `Debug` del corpo oscura il PIN.

### 7.4 Password SIP

La password SIP esce **solo** nella risposta di `POST /api/v1/extensions` e di
`POST /api/v1/extensions/{number}/sip-password` (`{"sip_password": "…"}`, 200), che la rigenera
con `services::extensions::regenerate_sip_password` come il pannello. La rigenerazione entra
nella v1 **[scelta mia]**: un'integrazione che ha perso la password non ha altra strada per
configurare il telefono. Audit senza la password.

### 7.5 Legame utente-interno (solo sessione)

`GET …/linkable-users` (utenti che si possono legare, per `username`) e `PUT …/{number}/user`
(`{"user_id": "…" | null}`, 200 con `{"number", "user"}`) usano `V1User` oltre alla guardia
`Extensions: Scrittura`: un'applicazione riceve 403 `user_required` **[scelta mia]**. Legare un
interno a una persona decide quali chiamate quella persona controlla (pezzi 5 e 10) e che cosa
vede nella Web CTI: è una decisione sull'identità, come utenti e ruoli, che il pezzo 2 non
concede alle applicazioni. Errori del servizio di oggi: interno inesistente 404, utente
inesistente o postazione 422 su `user_id`, utente o interno già legati 409 `conflict`. Audit
come oggi (`extension.user_link`, `extension.user_unlink`) con l'attore della sessione.

### 7.6 Follow-me e filtro segretaria

- `GET …/follow-me`: `{initial_ring_s, steps, confirm_external, active}`; 404 `not_found` se
  l'interno non esiste o non ha un follow-me (il messaggio dice quale dei due).
- `PUT …/follow-me`: il corpo di oggi (`FollowMeInput`: `steps`, `initial_ring_s` e
  `confirm_external` facoltativi; lo stato «attivo» non cambia); 200 con la sotto-risorsa.
- `PATCH …/follow-me`: `{"active": bool}` (unico campo in 7a); 404 senza follow-me; 503
  `unavailable` con Asterisk non raggiungibile (nulla cambia).
- `DELETE …/follow-me`: 204; toglie anche la chiave, come oggi.
- Il filtro segretaria segue lo stesso schema (`SecretaryFilterInput` di oggi nel `PUT`,
  `{"active": bool}` nel `PATCH`, `secretary::toggle`). Il `GET` maschera i numeri di
  `pass_numbers` con `secretary::get_for_viewer` quando il chiamante non ha
  `PersonalData: Lettura` (`V1Caller::level`), come oggi con la sessione.

## 8. Postazioni condivise (`Extensions`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/hot-desks` | `GET /api/v1/hot-desks` | Extensions: Elenco |
| — | `GET /api/v1/hot-desks/{desk}` | Extensions: Elenco |
| `PUT /{t}/hot-desks/{desk}` (form `user`) | `PUT /api/v1/hot-desks/{desk}/occupant` | Extensions: Scrittura |
| `DELETE /{t}/hot-desks/{desk}` | `DELETE /api/v1/hot-desks/{desk}/occupant` | Extensions: Scrittura |

- Risorsa `HotDesk`: `desk`, `display_name`, `occupant`, `occupant_name` (`DeskStatus` di oggi).
  Elenco per `desk`, filtro `occupied` (`true`/`false`). Il dettaglio di una postazione è nuovo
  (lo si trova già nell'elenco: un `GET` per numero è la forma della v1) **[scelta mia]**; 404 se
  il numero non è una postazione.
- `PUT …/occupant`: `{"extension": "102"}` → `hotdesk::login` (regole del telefono senza PIN,
  come il pannello); 200 con la postazione. `DELETE …/occupant`: `hotdesk::logout`, 204 anche
  se era già libera.
- Errori: quelli del servizio (`Malformed` → 422 su `desk` o `extension`), Asterisk non
  raggiungibile 503 `unavailable`.

## 9. Trunk (`Trunks`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/trunks` | `GET /api/v1/trunks` | Trunks: Elenco |
| `POST /{t}/trunks` | `POST /api/v1/trunks` | Trunks: Scrittura |
| `GET /{t}/trunks/{name}` | `GET /api/v1/trunks/{name}` | Trunks: Lettura |
| `PUT /{t}/trunks/{name}` | `PATCH /api/v1/trunks/{name}` | Trunks: Scrittura |
| `PUT /{t}/trunks/{name}/limit` | campo `max_channels` del `PATCH` | Trunks: Scrittura |
| `PUT /{t}/trunks/{name}/foreign-cli` | campo `accepts_foreign_cli` del `PATCH` | Trunks: Scrittura |
| `PUT /{t}/trunks/{name}/tariff` | `PUT /api/v1/trunks/{name}/tariff` | Trunks: Scrittura |
| `DELETE /{t}/trunks/{name}` | `DELETE /api/v1/trunks/{name}` | Trunks: Scrittura |

- Risorsa `Trunk` = `TrunkInfo` di oggi: `name`, `display_name`, `host`, `port`, `username`,
  `auth_mode`, `caller_id`, `approval` e `rejection_reason` (della piattaforma, sola lettura),
  `tariff`, `max_channels`, `accepts_foreign_cli`, `transport`, `encryption`. Mai la password.
  Elenco per `name`, filtri `q` (nome o nome visualizzato) e `auth_mode`.
- `POST`: i campi del form di oggi (`name`, `display_name`, `host`, `port`, `auth_mode`,
  `username`, `password`, `caller_id`, `transport`, `encryption`), stesse regole (credenziali
  obbligatorie con la registrazione, host condiviso, TLS).
- `PATCH`: `display_name`, `host`, `port`, `auth_mode`, `username`, `password`, `caller_id`
  (`null` toglie), `transport`, `encryption`, `max_channels` (`null` = nessun limite),
  `accepts_foreign_cli`. **`password` assente tiene quella salvata** **[scelta mia]** (la REST di
  oggi la chiedeva a ogni modifica di un trunk con registrazione): il servizio la prende dal
  documento salvato, e la chiede solo se il trunk passa da `ip` a registrazione senza averne una.
  Un trunk `ip` a cui cambiano host, porta o modo torna in attesa d'approvazione, come oggi.
- `PUT …/tariff`: `{"tariff": [{"prefix", "per_minute", "setup"}]}` (importi interi in
  decimillesimi, come oggi); 200 con il trunk.
- `Debug` dei corpi oscura la password (`hidden_password`).

## 10. Rotte in uscita (`Routes`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/outbound-routes` | `GET /api/v1/outbound-routes` | Routes: Elenco |
| `POST /{t}/outbound-routes` | `POST /api/v1/outbound-routes` | Routes: Scrittura |
| `GET /{t}/outbound-routes/{name}` | `GET /api/v1/outbound-routes/{name}` | Routes: Lettura |
| `PUT /{t}/outbound-routes/{name}` | `PATCH /api/v1/outbound-routes/{name}` | Routes: Scrittura |
| `DELETE /{t}/outbound-routes/{name}` | `DELETE /api/v1/outbound-routes/{name}` | Routes: Scrittura |
| `PUT /{t}/outbound-routes/{name}/rules` | `PUT /api/v1/outbound-routes/{name}/rules` | Routes: Scrittura |
| `PUT /{t}/outbound-routes/{name}/rules/order` | `PUT /api/v1/outbound-routes/{name}/rules/order` | Routes: Scrittura |
| `PUT /{t}/outbound-routes/{name}/fallback` | `PUT /api/v1/outbound-routes/{name}/fallback` | Routes: Scrittura |
| `PUT /{t}/outbound-routes/{name}/record` | `PUT /api/v1/outbound-routes/{name}/record` | Routes: Scrittura |
| `GET /{t}/outbound-routes-refused-identity` | `GET /api/v1/outbound-routes/refused-identity` | Routes: Elenco |

- Risorsa `OutboundRoute` = `OutboundRouteInfo`: `name`, `priority`, `pattern`, `strip`,
  `prepend`, `trunk` (primo del gruppo «altrimenti»; in scrittura sostituisce solo il primo, come
  oggi), `caller_id`, `rules`, `fallback`, `record`. Elenco per `(priority, name)` come oggi,
  filtro `trunk` (rotte che hanno quel trunk nel gruppo «altrimenti» o in una regola).
- `POST`: `name`, `priority`, `pattern`, `trunk` obbligatori, `strip` (0), `prepend` (`""`),
  `caller_id` facoltativi. `PATCH`: `priority`, `pattern`, `strip`, `prepend`, `trunk`,
  `caller_id` (`null` toglie). Priorità già usata 409 `duplicate` su `priority`.
- Sotto-risorse: il corpo JSON di oggi (`{"rules": [...]}`, `TrunkGroup`, `RecordOption`); 200
  con la rotta. Riordino con un elenco che non ha esattamente le regole salvate 422; regole
  cambiate nel frattempo 409 `conflict`.
- `refused-identity`: le rotte da cui le chiamate rinviate fuori sono rifiutate per mancanza di
  identità (`RefusedIdentity` di oggi: `route`, `trunk`), come collezione ordinata per `route`.
  `refused-identity` non è un nome di rotta valido (niente `-`).

## 11. Rotte in entrata (`Routes`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/inbound-routes` | `GET /api/v1/inbound-routes` | Routes: Elenco |
| `POST /{t}/inbound-routes` | `POST /api/v1/inbound-routes` | Routes: Scrittura |
| `GET /{t}/inbound-routes/{name}` | `GET /api/v1/inbound-routes/{name}` | Routes: Lettura |
| `PUT /{t}/inbound-routes/{name}` | `PATCH /api/v1/inbound-routes/{name}` | Routes: Scrittura |
| `PUT /{t}/inbound-routes/{name}/external-class` | campo `external_class` del `PATCH` | Routes: Scrittura |
| `DELETE /{t}/inbound-routes/{name}` | `DELETE /api/v1/inbound-routes/{name}` | Routes: Scrittura |
| `PUT /{t}/inbound-routes/{name}/rules` | `PUT /api/v1/inbound-routes/{name}/rules` | Routes: Scrittura |
| `PUT /{t}/inbound-routes/{name}/rules/order` | `PUT /api/v1/inbound-routes/{name}/rules/order` | Routes: Scrittura |
| `PUT /{t}/inbound-routes/{name}/record` | `PUT /api/v1/inbound-routes/{name}/record` | Routes: Scrittura |

- Risorsa `InboundRoute` = `InboundRouteInfo`: `name`, `trunk`, `did`, `destination`
  (`{kind, number, priority, greeting}` del dominio), `rules`, `external_class`, `record`.
  Elenco per `name`, filtri `trunk` e `did`.
- `POST`: `name`, `trunk`, `did`, `destination` (oggetto, non più appiattito come nel form),
  `external_class` (obbligatoria con una destinazione `external`). `PATCH`: `trunk`, `did`,
  `destination` (intera), `external_class` (`null` toglie). Le regole di oggi: `(trunk, did)`
  già usati 409 `duplicate`; destinazione o classe inesistenti 422.

## 12. Classi di servizio (`Routes`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/classes-of-service` | `GET /api/v1/classes-of-service` | Routes: Elenco |
| `POST /{t}/classes-of-service` | `POST /api/v1/classes-of-service` | Routes: Scrittura |
| `GET /{t}/classes-of-service/{name}` | `GET /api/v1/classes-of-service/{name}` | Routes: Elenco (come oggi) |
| `PUT /{t}/classes-of-service/{name}` | `PATCH /api/v1/classes-of-service/{name}` | Routes: Scrittura |
| `DELETE /{t}/classes-of-service/{name}` | `DELETE /api/v1/classes-of-service/{name}` | Routes: Scrittura |

Risorsa `ClassOfService`: `name`, `description`, `allowed_routes` (lista di nomi, non più una
stringa separata da virgole). `POST`: `name`, `description` e `allowed_routes` (`[]`)
facoltativi. `PATCH`: `description` (`null` toglie), `allowed_routes`. Classe usata da interni o
come classe esterna: 409 `in_use` con `error.users`. Elenco per `name`, filtro `q`.

## 13. Orari (`Routes`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/schedules` | `GET /api/v1/schedules` | Routes: Elenco |
| `POST /{t}/schedules` | `POST /api/v1/schedules` | Routes: Scrittura |
| `POST /{t}/schedules/italian-holidays` (form `name`) | `POST /api/v1/schedules/italian-holidays` | Routes: Scrittura |
| `GET /{t}/schedules/{name}` | `GET /api/v1/schedules/{name}` | Routes: Elenco (come oggi) |
| `GET /{t}/schedules/{name}/preview` | `GET /api/v1/schedules/{name}/preview` | Routes: Elenco |
| `PUT /{t}/schedules/{name}` | `PATCH /api/v1/schedules/{name}` | Routes: Scrittura |
| `DELETE /{t}/schedules/{name}` | `DELETE /api/v1/schedules/{name}` | Routes: Scrittura |

- Risorsa `Schedule`: `name`, `description`, `rules` (`ScheduleRule` del dominio). Elenco per
  `name`, filtro `q`.
- `POST`: il corpo JSON di oggi. `POST …/italian-holidays`: `{"name": "…"}`, 201 con l'orario.
  `PATCH`: `description` (`null` toglie), `rules` (lista intera).
- Anteprima: `from` (`AAAA-MM-GG`, giorno civile nel fuso del tenant; predefinito oggi) e `days`
  (1-366, predefinito 7; fuori 422 su `days`) **[scelta mia per il limite]**. Risposta
  `{"days": [{"date": "AAAA-MM-GG", "times": [{"start", "end"}]}]}` (un oggetto, non una
  collezione a pagine). `from` non è un istante: resta una data civile, come l'orario.
- Orario usato da rotte o da altri orari: 409 `in_use` con `error.users` (oggi il corpo era
  `{"in_use_by": [...]}`). Riferimento circolare o orario richiamato inesistente 422.

Nota (2026-12-12, chiusura del pezzo): nell'OpenAPI gli schemi delle risorse dei §12 e §13 si
chiamano `ClassInfo` e `ScheduleInfo` (i tipi del servizio), non `ClassOfService` e `Schedule`:
quei nomi sono dei tipi d'archivio del dominio, che hanno `created_at` e non devono entrare nel
documento (test `openapi_lists_class_and_schedule_routes`). La forma dei campi è quella dei §12 e
§13.

## 14. Impostazioni del tenant (`Cdr`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/settings/timezone`, `GET /{t}/settings/language` | `GET /api/v1/settings` | Cdr: Lettura |
| `PUT /{t}/settings/timezone`, `PUT /{t}/settings/language` | `PATCH /api/v1/settings` | Cdr: Scrittura |
| `GET /{t}/settings/smtp` | `GET /api/v1/settings/smtp` | Cdr: Lettura |
| `PUT /{t}/settings/smtp` | `PUT /api/v1/settings/smtp` | Cdr: Scrittura |
| `DELETE /{t}/settings/smtp` | `DELETE /api/v1/settings/smtp` | Cdr: Scrittura |
| `POST /{t}/settings/smtp/test` | `POST /api/v1/settings/smtp/test` | Cdr: Scrittura |
| `GET /{t}/settings/email-template` | `GET /api/v1/settings/email-template` | Cdr: Lettura |
| `PUT /{t}/settings/email-template` | `PUT /api/v1/settings/email-template` | Cdr: Scrittura |

- `Settings`: `timezone` (IANA), `language` (`it`/`en`), `default_country` (ISO 3166-1 alpha-2),
  `cdr_retention_months`, `mask_external_names`, `cdr_default_path_view`: i campi di
  `TenantSettings` che il pannello già gestisce **[scelta mia]** (la REST di oggi esponeva solo
  fuso e lingua; una risorsa sola con `PATCH` è la forma della v1). I campi delle registrazioni
  (`recording_retention_days`, `recording_announce_sound`) restano fuori: li porta 7b in
  `/api/v1/settings/recordings`.
- `PATCH /api/v1/settings`: i campi presenti, con le regole di `cdr::settings_update` (fuso
  sconosciuto 422 su `timezone`, Paese 422 su `default_country`, conservazione 422 su
  `cdr_retention_months`: il servizio oggi la segnala su `retention_months`, la v1 riporta il
  nome del campo del corpo); rigenera solo se cambiano fuso o lingua, come oggi.
- SMTP: `GET` → `SmtpView` (`password_set`, mai la password) o 404 `not_found` se non
  configurato; `PUT` → `SmtpInput` di oggi (password assente = tiene quella salvata, solo se host,
  porta, utente e sicurezza non cambiano), 200 con `SmtpView`; `DELETE` 204; `POST …/test` 200
  con `{"sent": bool, "error": string | null}` senza il testo del server, come oggi.

  Nota (2026-12-12, review finale del pezzo): nella v1, se l'invio non riesce, `error` è sempre
  lo stesso messaggio generico in italiano (`api_v1::settings::SMTP_TEST_FAILED`), uguale per
  server mancante, timeout, connessione rifiutata e codice SMTP; il tipo e il codice vanno solo
  nel log a livello `info`, senza password. Con un `PUT /settings/smtp` di host e porta liberi,
  un errore che distingue i casi farebbe della prova una sonda di porte e banner della rete
  interna. Il pannello resta com'è. Nel backlog della Fase 11: allowlist di host e porte per il
  server SMTP del tenant e un limite di frequenza dedicato alla prova.
- Modello dell'email: `EmailTemplate` di oggi in `GET` e `PUT` (200 con il modello).

## 15. Mappa riassuntiva

71 rotte vecchie, 66 rotte v1:

| Famiglia | Rotte vecchie tolte | Rotte v1 |
|---|---|---|
| Interni (§7) | 19 | 18 |
| Postazioni (§8) | 3 | 4 |
| Trunk (§9) | 8 | 6 |
| Rotte in uscita (§10) | 10 | 10 |
| Rotte in entrata (§11) | 9 | 8 |
| Classi (§12) | 5 | 5 |
| Orari (§13) | 7 | 7 |
| Impostazioni (§14) | 10 | 8 |

Le `PermissionDeclaration` delle rotte vecchie spariscono con i loro moduli; quelle nuove
dichiarano il percorso v1.

## 16. Errori

| Caso | Stato e codice |
|---|---|
| Nessuna credenziale, token non valido | 401 `unauthenticated` (e i codici del pezzo 2) |
| Livello insufficiente | 403 `forbidden` |
| Legame utente-interno con un'applicazione | 403 `user_required` |
| `Yggdrasil-Tenant` diverso | 403 `tenant_mismatch` |
| Risorsa o sotto-risorsa inesistente, interno di un altro tenant | 404 `not_found` |
| JSON rotto, cursore illeggibile, `limit` fuori | 400 `validation` |
| Campo non valido, campo sconosciuto, `{}` nel `PATCH`, riferimento mancante, filtro non valido | 422 `validation` con `field` |
| Identificatore, priorità o `(trunk, did)` già usati | 409 `duplicate` con `field` |
| Elemento usato da altri (classe, orario, interno destinazione, trunk) | 409 `in_use` con `users` |
| Conflitto di stato (regole cambiate, host di un trunk occupato, utente già legato) | 409 `conflict` |
| Oltre la frequenza | 429 `rate_limited` |
| Asterisk non raggiungibile per AstDB | 503 `unavailable` |
| Rigenerazione fallita, errore del database | 500 `internal` |

`message` in italiano dal dominio, come oggi. Nessun messaggio nomina un altro tenant.

Nota (2026-12-11, revisione del Task 4): il 422 per un campo sconosciuto vale per i corpi di primo
livello, compresi quelli delle sotto-risorse (`…/fallback` e `…/record` hanno corpi specchio
senza campi sconosciuti). I tipi del dominio annidati nei corpi (`Destination`, `OutboundRule`,
`InboundRule`, `OutboundConditions`) si leggono anche da MongoDB e restano tolleranti: un campo
sconosciuto annidato è accettato e ignorato. Rifiutarlo è nel backlog della Fase 11.

## 17. Permessi e audit

### 17.1 Permessi

Riassunto (dettaglio nelle tabelle §7-§14): `Extensions` Elenco per elenchi, follow-me, filtro
segretaria e postazioni, Lettura per il dettaglio dell'interno, Scrittura per ogni scrittura e per
`linkable-users`; `Trunks` Elenco, Lettura, Scrittura; `Routes` Elenco per elenchi, classi, orari
e anteprima, Lettura per il dettaglio delle rotte, Scrittura per le scritture; `Cdr` Lettura e
Scrittura per le impostazioni. Ogni rotta ha la sua `PermissionDeclaration` con il percorso v1.
I numeri di `pass_numbers` del filtro segretaria si vedono con `PersonalData: Lettura`.

### 17.2 Audit

Ogni scrittura riuscita dalla v1 scrive una voce nel registro del tenant con attore
`V1Caller::audit_name()` (`user_id` o `applicazione:<id>`), attraverso un servizio nuovo
`services::config_audit` chiamato dal handler dopo il servizio **[scelta mia]** (§27, Ruling 7).
Un errore dell'audit va nel log e non cambia la risposta, come `set_user_link`.

| Azione | Soggetto |
|---|---|
| `extension.create`, `extension.update`, `extension.delete` | numero |
| `extension.pin_set`, `extension.pin_clear`, `extension.sip_password` | numero (mai il valore) |
| `extension.follow_me`, `extension.follow_me_delete`, `extension.follow_me_active` | numero (`active` con `: on`/`: off`) |
| `extension.secretary_filter`, `extension.secretary_filter_delete`, `extension.secretary_filter_active` | numero (come sopra) |
| `extension.user_link`, `extension.user_unlink` | come oggi, dal servizio |
| `hot_desk.login`, `hot_desk.logout` | `<postazione> ← <interno>` / postazione |
| `trunk.create`, `trunk.update`, `trunk.delete`, `trunk.tariff` | nome (mai la password) |
| `outbound_route.create`, `.update`, `.delete`, `.rules`, `.rules_order`, `.fallback`, `.record` | nome |
| `inbound_route.create`, `.update`, `.delete`, `.rules`, `.rules_order`, `.record` | nome |
| `class_of_service.create`, `.update`, `.delete` | nome |
| `schedule.create`, `.update`, `.delete` | nome (le festività italiane sono `schedule.create`) |
| `settings.update` | nomi dei campi cambiati |
| `settings.smtp`, `settings.smtp_delete`, `settings.smtp_test` | host (mai utente né password) |
| `settings.email_template` | — |

`PATCH` senza alcun cambio reale scrive comunque la voce **[scelta mia]**: il servizio non
confronta tutti i campi, e una scrittura chiesta resta una scrittura.

## 18. Reload di Asterisk

- Ogni scrittura di configurazione della v1 passa dal servizio di oggi, che chiama
  `regenerate_and_reload`: rigenera i file di tutti i tenant **prima** di rispondere, notifica
  il supervisore e la semina di AstDB. Il supervisore accorpa le notifiche in 500 ms
  (`RELOAD_COALESCE_WINDOW`) e ricarica via ARI i moduli di `RELOAD_MODULES`. La risposta non
  aspetta il reload: la configurazione vale entro qualche centinaio di millisecondi, come per il
  pannello **[scelta mia]** (§27, Ruling 5).
- **Al più una rigenerazione per richiesta**: i `PATCH` composti (interno con campi base e
  opzioni, rotta in entrata con classe esterna, trunk con limite e CLI) scrivono tutto e
  rigenerano una volta. Le operazioni che oggi non rigenerano (stato «attivo» di follow-me e
  filtro, occupante di una postazione, SMTP e modello dell'email, `PATCH` delle impostazioni senza
  cambio di fuso o lingua) non rigenerano neanche dalla v1.
- **Rigenerazione fallita**: 500 `internal`, il messaggio resta nel log; il documento è già
  scritto (come oggi): la prossima scrittura o il riavvio rigenerano. Backlog: rendere la
  rigenerazione transazionale.
- **Asterisk fermo**: le scritture di configurazione riescono (i file si scrivono, la notifica fa
  ripartire o ricaricare Asterisk quando torna); le operazioni su AstDB rispondono 503
  `unavailable` e non cambiano nulla.
- Nei test Rust si verifica una notifica per scrittura con il contatore del `Notify` già usato
  dai test di oggi (`reload_notified`); nelle sezioni end-to-end, dove la prova chiama subito
  dopo la scrittura, si aspetta `reload_ok_since` come oggi.

## 19. OpenAPI e inventario

- Ogni handler con `#[utoipa::path]` (risposte 200/201/204, 400, 401, 403, 404, 409, 422, 429 e
  503 dove può accadere), schemi `ToSchema` per risorse e corpi.
- I tipi di dominio usati nei corpi ricevono `ToSchema` in `yggdrasil-telephony` dietro una
  feature nuova **`openapi`** (dipendenza facoltativa `utoipa` dal workspace), attivata dal
  server **[scelta mia]**: un solo tipo per il filo e per lo schema, niente copie da tenere
  allineate. I campi `jiff` si descrivono come stringhe con il formato. Il `Cargo.lock` non
  guadagna pacchetti: cambia solo l'elenco delle dipendenze di `yggdrasil-telephony`.
- Le rotte di 7a stanno in moduli propri di `api_v1/` (`extensions.rs` con le postazioni,
  `trunks.rs`, `call_routes.rs`, `classes.rs`, `schedules.rs`, `settings.rs`), ciascuno con la
  sua lista `ROUTES: &[V1Route]` e il suo `#[derive(OpenApi)] struct Doc`. Il router, gli
  inventari e `openapi()` le leggono da una funzione unica `api_v1::all_routes()` e uniscono i
  documenti **[scelta mia]**: i task paralleli non toccano lo stesso `mod.rs`.
- Test d'inventario nuovo `old_config_routes_gone`: ognuna delle 71 rotte del §15 (con valori
  concreti al posto dei parametri), chiesta al router completo (`app_router`) con la sessione
  dell'amministratore, non dà mai un 2xx né un corpo JSON: risponde il fallback del pannello
  (404, 405 o un rinvio 3xx, come per `/percorso/che/non/esiste` in
  `unknown_v1_path_is_json_404_outside_stays_the_panel`); nessuna `PermissionDeclaration` ha più
  quei percorsi.

## 20. Pannello e TUI

Non cambiano. Verificato nel codice il 2026-12-10:
- le pagine del pannello (`/:tenant/admin/extensions`, `…/trunks`, `…/outbound-routes`,
  `…/inbound-routes`, `…/schedules`, …, in `crates/yggdrasil-ui/src/app.rs`) sono pagine SSR che
  chiamano server function (`/api/<nome>`): `ui_extensions.rs`, `ui_trunks.rs`, `ui_routes.rs`,
  `ui_classes.rs`, `ui_schedules.rs`, `ui_voicemail.rs` (SMTP e modello), `ui_cdr.rs`
  (impostazioni) usano solo `services::*`;
- nessun sorgente di `yggdrasil-ui` o `yggdrasil-tui` contiene un percorso della REST di 7a;
- il canale della TUI (`tui_channel/`) passa per `ui_manage`, `ui_extensions` e gli altri `ui_*`,
  mai per i router REST;
- gli unici riferimenti a `crate::extensions`, `crate::trunks`, `crate::call_routes`,
  `crate::classes`, `crate::schedules`, `crate::settings` fuori dai moduli stessi sono i `merge`
  di `app.rs`.

Le funzioni di servizio usate dal pannello non cambiano firma: i `patch` del §21 sono funzioni
nuove accanto a quelle di oggi. I test `ui_*` e `tui_channel` restano invariati e verdi.

## 21. Servizi

Funzioni nuove, accanto a quelle di oggi (che pannello e TUI continuano a usare):
- `services::extensions::patch(state, ctx, number, ExtensionPatch) -> Result<ExtensionInfo, ServiceError>`:
  legge l'interno, applica i campi, valida modifica e opzioni, scrive con le funzioni di dominio di
  oggi (le opzioni passano da `apply_options`, così presenza, postazioni e specchi restano
  allineati come dal pannello), rigenera una volta;
- `services::trunks::patch(state, ctx, name, TrunkPatch) -> Result<TrunkInfo, ServiceError>`:
  password salvata se assente, limite e CLI estraneo nella stessa scrittura;
- `services::routes::patch_outbound`, `services::routes::patch_inbound` (classe esterna compresa);
- `services::classes::patch`, `services::schedules::patch`;
- `services::cdr::settings_patch(state, ctx, SettingsPatch) -> Result<TenantSettings, ServiceError>`;
- `services::config_audit::record(ctx, actor: &str, action: ConfigAction, subject: &str)` con
  `ConfigAction` (enum delle azioni del §17.2, `as_str()`).
Le regole restano dove sono: i `patch` riusano le validazioni di oggi, non le copiano.

## 22. Test Rust da convertire

File di `crates/yggdrasil-server/tests/it/` che usano le rotte vecchie (router di 7a o percorsi):

| File | Cosa usa oggi | Conversione |
|---|---|---|
| `extensions.rs` | CRUD, opzioni, PIN, permessi | v1 interni |
| `hotdesk.rs` | postazioni, opzioni, classi, dichiarazioni | v1 postazioni e interni |
| `trunks.rs` | CRUD trunk | v1 trunk |
| `call_routes.rs` | rotte, trunk, interni, dichiarazioni | v1 rotte |
| `routing_rules.rs` | regole, riordino, listino, limite, dichiarazioni | v1 rotte e trunk |
| `classes.rs` | CRUD classi | v1 classi |
| `schedules.rs` | orari, anteprima, fuso, dichiarazioni | v1 orari e impostazioni |
| `telephony_end_to_end.rs` | creazione di interni e trunk dal router | v1 |
| `voicemail_spool.rs` | creazione e cancellazione di interni | v1 |
| `api_v1_personal.rs` | legame utente-interno, interni | v1 interni (sessione) |
| `call_apps_api.rs` | follow-me, rotte, identità rifiutate, lingua, CLI estraneo; elenco di dichiarazioni | v1 per le parti di 7a; il resto resta a 7b |
| `call_services_api.rs` | filtro segretaria; elenco di dichiarazioni | v1 filtro |
| `recordings_api.rs` | opzioni dell'interno, registrazione delle rotte | v1 per le parti di 7a; `/settings/recordings` resta |
| `voicemail_api.rs` | SMTP, prova, modello | v1 impostazioni; `/extensions/{n}/voicemail` resta |

Regole della conversione: ogni asserzione di oggi resta con il percorso, il metodo, il corpo e lo
stato della v1 (§23.2 per le differenze); i test sui permessi vecchi diventano test v1 nei file
`api_v1_*` nuovi; gli elenchi di `PermissionDeclaration` attese nei test passano ai percorsi v1.
Nessun test esistente fuori da questi file cambia, salvo quelli d'inventario per le rotte nuove.

## 23. Sezioni end-to-end e demo da convertire

### 23.1 Sezioni

Righe di `packaging/test/in-container-test.sh` che chiamano rotte di 7a (conteggio del
2026-12-10, esclusi `/extensions/{n}/voicemail` e `/settings/recordings`, che restano a 7b):

| Sezione | Righe | Risorse |
|---|---|---|
| preambolo (`skip_prepare`) | 2 | rotte in entrata, trunk |
| 16c | 22 | interni, rotte, trunk |
| 16d | 4 | interni |
| 16e | 2 | interni |
| 16g | 19 | classi, interni, postazioni, rotte in uscita |
| 16h | 27 | rotte, orari, impostazioni, trunk |
| 16i | 25 | classi, interni, postazioni, rotte, trunk |
| 16j | 9 | interni, rotte in entrata |
| 16k | 12 | interni, rotte in entrata, impostazioni (SMTP) |
| 16l | 7 | interni, rotte |
| 16m | 7 | interni, rotte in entrata, trunk |
| 16n | 13 | interni, rotte in entrata |
| 16o | 10 | interni |
| 16p | 13 | interni |
| 16q | 8 | interni |
| 16r | 24 | interni, rotte in uscita, trunk |
| 16s | 4 | interni |
| 16t | 9 | interni, rotte, orari |
| 16u | 21 | interni, rotte in entrata, orari |
| 16v | 10 | interni |
| f4a | 14 | interni (legame utente) |
| f4b | 7 | interni, rotte in entrata |
| f4c | 7 | interni, rotte in entrata |
| f4d | 10 | interni, rotte in entrata |
| f4e | 4 | interni |
| f4f | 11 | interni, postazioni |

La 16f e le sezioni 17-21 non ne usano. Funzioni dell'intestazione da convertire: `skip_prepare`,
`desk_occupant`, `set_timezone`, `ca_phone`, `ca_did`, `ca_fm_copy`, `ca_queue_lacks_110`,
`vk_ext`, `vk_smtp_test`, `sec_ext`, `bk_admin_ok`, `bk_ext_field`, `bk_route_destination`,
`fq_restore_names`, `tr_ext`, `tr_encryption`, `tr_enc_of`, `ts_ext`, `ts_encryption`,
`pc_link`, `pc_ext_user`, `pc_admin_ok`, `f4f_desk_occupant`. Le chiamate convertite usano
l'aiuto `v1` con la sessione (`$acme_cookie` o il cookie della sezione); `api` resta per le rotte
di 7b. Ogni `check` resta, con il testo che nomina il percorso v1.

### 23.2 Regole della conversione (vale anche per i test Rust e la demo)

| Oggi | v1 |
|---|---|
| form urlencoded | JSON (attenzione agli accenti e agli apici nei nomi) |
| `PUT …/options`: campi assenti azzerati (`class_of_service` nessuna, `max_devices` 1, `mobile_number` nessuno, `hot_desk` falso), altri invariati | `PATCH /api/v1/extensions/{n}` con **i quattro campi sempre presenti** (`null`, `1`, `null`, `false` se mancavano) più quelli che il form aveva |
| `PUT /extensions/{n}`: `display_name` obbligatorio, `outbound_caller_id` vuoto = tolto | `PATCH` con `display_name` e `outbound_caller_id: null` |
| `PUT` di una rotta in uscita: `strip` 0, `prepend` `""`, `caller_id` tolto se assenti | `PATCH` con i tre campi espliciti |
| `PUT` di una rotta in entrata: destinazione appiattita | `PATCH` con `destination` oggetto |
| `PUT` di una classe: `allowed_routes` assente = nessuna rotta | `PATCH` con `allowed_routes: []` esplicito |
| `PUT` di un orario: `rules` assente = nessuna regola | `PATCH` con `rules: []` esplicito |
| `PUT` di un trunk con la password | `PATCH` (la password si può omettere) |
| `PUT …/limit`, `…/foreign-cli`, `…/external-class`, `…/follow-me/active`, `…/secretary-filter/active`, `/settings/timezone`, `/settings/language` | campo del `PATCH` corrispondente |
| elenco = array JSON | `{"items": [...], "next_cursor"}`: espressioni `d[...]` su `d["items"]`, sempre con `?limit=200` (acme ha più di 50 interni a fine prova) o con il `GET` del singolo |
| `DELETE` 200 (interni, trunk, classi) | 204 |
| `PUT` 200 senza corpo | 200 con la risorsa |
| 400 per un identificatore non valido | 422 `validation` |
| 409 di un orario con `in_use_by` | 409 `in_use` con `error.users` |
| `GET /hot-desks` array | `GET /api/v1/hot-desks?limit=200` o `GET /api/v1/hot-desks/{desk}` |

### 23.3 Demo

`packaging/dev/demo-provision.sh` crea interni, trunk, rotte, classe, orario delle festività,
opzioni, PIN, follow-me, filtro segretaria, listino, limite e regole con la REST di oggi. Le
chiamate di 7a passano alla v1 (un aiuto `v1` accanto ad `api`, con `seed_one` che sa leggere un
`GET` v1); code e casella vocale restano su `api` fino a 7b. La demo deve dare lo stesso stato
di prima, verificato con `packaging/dev/run-demo.sh` su una demo nuova e su una già seminata.

## 24. Prova end-to-end: sezione f4g

Su debian-12 e alpine-3.22, dopo la `f4f` e prima della 17, chiedendo solo la `16c`
(`[f4g]=16c` in `e2e_select`). Dati verificati liberi nell'intero script il 2026-12-10: interni
**173**, **174**, **175** (postazione), porte **5122-5124**; il trunk `prov` della 16c (per IP,
approvato) per le chiamate. Nomi nuovi con il prefisso `f4g`: applicazioni `f4g-config`
(`Extensions: Scrittura`, `Trunks: Scrittura`, `Routes: Scrittura`, `Cdr: Lettura`) e
`f4g-lettore` (`Extensions: Elenco`), trunk `f4gtrunk`, rotte `f4gout` e `f4gin`, classe
`f4gclasse`, orario `f4gorario`, DID scelto dal Task del piano fra quelli liberi.

1. **Contratto**: `GET /api/v1/openapi.json` contiene le 66 rotte del §15; con `f4g-lettore`
   `GET /api/v1/extensions` 200 e `POST` 403 `forbidden`; senza credenziale 401; una rotta
   vecchia per famiglia (`/acme/extensions`, `/acme/trunks`, `/acme/outbound-routes`,
   `/acme/inbound-routes`, `/acme/classes-of-service`, `/acme/schedules`,
   `/acme/settings/timezone`, `/acme/hot-desks`) non dà più un 2xx né un corpo JSON.
2. **Interno dal token**: `POST /api/v1/extensions` 173 e 174 con `f4g-config` → 201 con
   `sip_password`; il dettaglio non la mostra; 173 si registra con quella password (SIPp
   `register.xml`); `POST …/sip-password` dà una password nuova, la vecchia non registra più, la
   nuova sì.
3. **PATCH composto**: su 174 `display_name` e `class_of_service` `f4gclasse` in una richiesta
   (200, poi `reload_ok_since`); un `PATCH` con `display_name` nuovo e `max_devices` 9 è 422 su
   `max_devices` e il dettaglio di 174 resta com'era, nome compreso (il conteggio delle
   rigenerazioni si prova nei test Rust, §18).
4. **Rotte e classe**: `f4gout` sul trunk `prov`, `f4gclasse` senza `f4gout` → 174 chiama un
   numero esterno ed è rifiutato; `PATCH` della classe con `allowed_routes: ["f4gout"]` → la
   stessa chiamata arriva al SIPp dell'operatore.
5. **Rotta in entrata con orario**: `f4gorario` sempre chiuso, `f4gin` (DID → 173) con una regola
   «fuori orario → hangup»; una chiamata dall'operatore è chiusa; `PUT …/rules` con `[]` → la
   chiamata squilla 173 (UAS).
6. **Trunk**: `f4gtrunk` con registrazione creato, `PATCH` di `max_channels` e
   `accepts_foreign_cli` senza password → 200, la password salvata resta (il `pjsip.conf`
   generato ha ancora la stessa riga di password, confrontata con `grep -c` senza stamparla);
   `PUT …/tariff`; `DELETE` 204.
7. **Postazione e follow-me**: 175 postazione (`PATCH hot_desk`), `PUT /api/v1/hot-desks/175/occupant`
   con 173 → occupata, `DELETE` → libera; follow-me di 173 con `PUT`, `PATCH {"active": true}`,
   la chiave AstDB `ygg/acme/followme/173` vale `1`.
8. **Impostazioni**: `PATCH /api/v1/settings` del fuso e ritorno, con `reload_ok_since`; SMTP
   `PUT` con password → `GET` con `password_set: true` e senza password.
9. **Legame utente**: con `f4g-config` `PUT /api/v1/extensions/173/user` → 403 `user_required`;
   con la sessione di mrossi 200.
10. **Tenant**: `Yggdrasil-Tenant: beta` con il token di acme → 403 `tenant_mismatch`; con la
    sessione di beta 173 non esiste (404).
11. **Audit e riservatezza**: voci `extension.create`, `extension.sip_password`,
    `outbound_route.create`, `class_of_service.update`, `trunk.update`, `settings.smtp` con
    attore `applicazione:<id>` o l'utente; la password SIP, la password del trunk e dell'SMTP non
    compaiono nel log del servizio né nell'audit.

## 25. Documenti

README (sezione API: risorse di configurazione, `PATCH`, sotto-risorse, password SIP, legame
solo con la sessione; elenco delle rotte vecchie tolte), packaging/README (sezione `f4g`,
conversioni, demo), JOURNAL, STATE (prossima azione: pezzo 7b), roadmap (Fase 4: pezzo 7a
chiuso), scomposizione (le code passano a 7b).

## 26. Lasciato a chi costruisce

Disposizione interna dei moduli `api_v1/*`, nomi delle strutture dei corpi, ordine dei campi nelle
risposte, testi esatti dei messaggi nuovi, nomi dei test non elencati nel piano, forma degli aiuti
della shell per la conversione, ordine delle conversioni dentro le sezioni.

## 27. Approcci considerati

### 27.1 Come dividere il pezzo 7

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | un pezzo solo | una sola prova completa | ≈150 rotte e quasi tutte le sezioni end-to-end in un branch |
| **B** | 7a configurazione di base, 7b applicazioni di chiamata | branch più corti; 7b trova il modello pronto | due giri di prove complete |

Scelta (decisione presa prima della spec): **B**.

### 27.2 Forma delle modifiche

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | `PUT` come oggi (sostituzione completa) | conversione meccanica | ogni client deve rileggere e rimandare tutto; i `PUT` di oggi azzerano campi in modo diverso per risorsa |
| **B** | `PATCH` sui campi presenti, sotto-risorse `PUT` solo per liste e oggetti annidati | convenzione della v1, un solo modo di cambiare un campo | servono funzioni `patch` nei servizi |

Scelta: **B**.

### 27.3 Schemi OpenAPI dei tipi di dominio

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | copie dei tipi in `api_v1` con `From` (come `PresenceStatusBody`) | dominio senza `utoipa` | decine di tipi annidati da tenere allineati |
| B | `value_type = Object` | nessun lavoro | OpenAPI inutile per regole e destinazioni |
| **C** | `ToSchema` nel dominio dietro la feature `openapi` | un tipo solo | una dipendenza facoltativa in `yggdrasil-telephony` |

Scelta: **C**.

## 28. Scelte prese in autonomia

1. Ruling: le code vanno in 7b, non in 7a — la scomposizione non le elenca in nessun pezzo; sono
   un'applicazione di chiamata come ring group e IVR, e i loro test (`queues.rs`) non toccano le
   risorse di 7a — costo se sbagliato: 11 rotte spostate di un pezzo, nessun lavoro rifatto.
2. Ruling: `POST` con i soli campi della creazione di oggi, il resto con `PATCH` e sotto-risorse —
   una creazione in più passi non sarebbe atomica, e aggiungere campi alla `POST` dopo è
   compatibile — costo: un integratore fa due chiamate per un interno con le opzioni.
3. Ruling: `PATCH` per i campi scalari, `PUT` per le sotto-risorse a lista o annidate — una sola
   regola per tutte le risorse, la forma JSON di oggi resta per le liste — costo: due stili di
   scrittura da documentare.
4. Ruling: `Malformed` diventa 422 e `Unavailable` 503 `unavailable` in tutta la v1 — un dato
   sbagliato nel corpo è sempre 422, e un 503 con codice `internal` confonde; nessuna rotta v1 di
   oggi li produce — costo: un client della REST di oggi che contava sul 400 (nessuno, non c'è
   un rilascio).
5. Ruling: la risposta non aspetta il reload di Asterisk — è il comportamento di pannello e REST
   di oggi, e il reload è accorpato in 500 ms — costo: un client che chiama subito dopo la
   scrittura può trovare la configurazione vecchia per un istante; se serve, un campo di stato
   del reload è un'aggiunta compatibile.
6. Ruling: elenchi filtrati e paginati in memoria nella v1 — gli elenchi di configurazione sono
   piccoli e i servizi li danno interi — costo: con migliaia di interni ogni pagina legge
   l'elenco intero (backlog, come per la presenza).
7. Ruling: audit delle scritture di configurazione solo dalla v1, in un servizio
   `config_audit` chiamato dal handler — cambiare firma a decine di funzioni usate dal pannello e
   dalla TUI andrebbe oltre il pezzo, e la convenzione chiede l'audit della v1 — costo: il
   registro non vede le scritture fatte dal pannello e dalla TUI finché la Fase 11 non sposta la
   chiamata nei servizi.
8. Ruling: impostazioni sotto il modulo `Cdr` come oggi — un modulo nuovo vorrebbe seed,
   migrazione dei ruoli e pannello — costo: un'applicazione con `Cdr: Lettura` (il caso tipico
   del gestionale) vede host, utente e mittente SMTP (mai la password).
9. Ruling: cellulare e numeri del follow-me non mascherati senza `PersonalData` — sono
   configurazione, e il pannello li mostra così; si maschera solo `pass_numbers` del filtro, come
   oggi — costo: chi ha `Extensions: Elenco` vede i cellulari dei colleghi.
10. Ruling: legame utente-interno solo con la sessione — è una decisione sull'identità, come
    utenti e ruoli che le applicazioni non toccano — costo: un'integrazione HR che lega gli
    interni aspetta i token personali (pezzo 10) o una decisione futura.
11. Ruling: rigenerazione della password SIP nella v1 — senza, un'integrazione che l'ha persa non
    configura il telefono — costo: una rotta in più che esce un segreto (una volta, con audit).
12. Ruling: `PATCH` del trunk senza password tiene quella salvata — rimandare la password a ogni
    modifica la fa viaggiare per niente — costo: il servizio la legge dal documento salvato.
13. Ruling: impostazioni generali come una risorsa con tutti i campi di `TenantSettings` del
    pannello, registrazioni escluse — una risorsa unica con `PATCH` invece di una rotta per campo;
    le registrazioni sono di 7b — costo: quattro campi che la REST di oggi non esponeva.
14. Ruling: `mobile_delay` fuori dalla risorsa dell'interno — dalla migrazione 8 è sempre
    assente — costo nullo.
15. Ruling: dettaglio di una postazione (`GET /api/v1/hot-desks/{desk}`) e occupante come
    sotto-risorsa — forma della v1, la rotta di oggi «PUT sulla postazione» non diceva che cosa
    sostituiva — costo: due percorsi diversi da quelli di oggi.
16. Ruling: limite di 1-366 giorni per l'anteprima degli orari — oggi non c'è limite e un valore
    enorme costa CPU — costo: chi vuole più di un anno chiede due anteprime.
17. Ruling: `ToSchema` dei tipi di dominio dietro la feature `openapi` di `yggdrasil-telephony` —
    un tipo solo per il filo e per lo schema — costo: una dipendenza facoltativa nel crate di
    dominio.
18. Ruling: rotte di 7a in moduli `api_v1/*` con le proprie `ROUTES` e il proprio `Doc`, unite da
    `all_routes()` — i task paralleli non si contendono `mod.rs` — costo: una funzione al posto
    della costante negli inventari.
19. Ruling: voce d'audit anche per un `PATCH` senza cambi — la scrittura è stata chiesta e fatta —
    costo: voci in più se un client rimanda la stessa risorsa.
20. Ruling: prova nuova `f4g` con il trunk `prov` della 16c — le chiamate hanno bisogno di un trunk
    approvato dalla piattaforma, e la 16c lo prepara — costo: la f4g dipende dalla 16c come le
    altre `f4`.
