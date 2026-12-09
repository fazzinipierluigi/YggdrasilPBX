# Applicazioni, token e prime risorse della v1 (Fase 4, pezzo 2) — spec

Data: 2026-12-09. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 2 — Applicazioni, token e prime risorse della v1». Parte da `develop` dopo il merge del
pezzo 1 (`d6ed6e7`) e i commit di questa spec e del suo piano; branch `feat/phase4-apps-tokens`.
Usa la migrazione degli utenti **4** (`USER_MIGRATIONS`), il seed delle ACL **10** e la sezione di
prova **f4b**.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
progettista, segnate **[scelta mia]** e raccolte in fondo nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Il pezzo 1 ha aperto la v1 con la sola sessione del pannello: un programma non ha ancora modo di
entrare. Questo pezzo dà al tenant le **applicazioni** (un'identità per programma, con i soli
permessi che le servono e token revocabili) e migra nella v1 le risorse dei casi d'uso dichiarati
dalla scomposizione: rubrica condivisa, contatti personali, storico chiamate e chiamate attive.
Alla fine uno sviluppatore con un token legge e scrive la rubrica, cerca ed esporta lo storico,
legge le chiamate attive, e riceve 403 su tutto il resto (uscita della fase, punto 2, salvo i
comandi sulle chiamate del pezzo 5).

## 2. Obiettivi

1. **Applicazioni del tenant** da API v1, pannello e TUI: nome, descrizione, permessi granulari
   (una lista di modulo e livello), attiva o sospesa, creazione, modifica, cancellazione.
2. **Token delle applicazioni**: più token per applicazione (rotazione), etichetta, scadenza
   facoltativa, mostrati **una volta sola**, nel DB solo l'hash, ultimo uso, revoca.
3. **Nessuna scalata**: chi crea o modifica un'applicazione non le concede più dei propri livelli
   (stessa regola dei ruoli del pezzo 1, §6.2), e non agisce su un'applicazione più forte di sé.
4. **Ingresso Bearer** nella v1 (`Authorization: Bearer <token>`) accanto alla sessione, con lo
   stesso estrattore, la stessa guardia di rotta e lo stesso corpo d'errore.
5. **Limitazione di frequenza** per token (429) e **token sbagliati** contati dal rilevamento
   delle intrusioni del pezzo 7 della Fase 2, fino al blocco dell'IP.
6. **Risorse migrate nella v1**: rubrica condivisa (con import ed export CSV e impostazioni del
   nome del chiamante), contatti personali e scelte personali (solo con la sessione), storico
   chiamate (ricerca, dettaglio, esportazione), chiamate attive del tenant e della piattaforma.
7. **Rotte vecchie tolte**: le REST `/{tenant}/contacts*`, `/{tenant}/me*`, `/{tenant}/cdr/export`,
   `/{tenant}/calls/active`, `/platform/calls/active`, salvo le rotte interne del pannello (§12);
   test Rust e sezioni end-to-end che le usavano passano alla v1.
8. **Audit** di ogni scrittura con l'applicazione come attore; **segreti** mai in log, audit,
   `Debug` o risposte dopo la creazione; collezioni nuove nel catalogo del backup.

## 3. Non obiettivi (questo pezzo)

- Token personali degli utenti: pezzo 10. Qui l'estrattore li prevede nel tipo, ma l'unico token
  che esiste è quello delle applicazioni; i contatti personali nella v1 accettano solo la sessione.
- Comandi sulle chiamate (click-to-call, attesa, trasferimento) e il loro permesso: pezzo 5.
- Eventi WebSocket e webhook: pezzi 3 e 9.
- Migrazione delle altre risorse (interni, trunk, rotte, registrazioni, voicemail, …): pezzi 7 e 8.
  In particolare il download delle registrazioni collegate a un record dello storico resta dov'è.
- Applicazioni della piattaforma e applicazioni senza tenant (decisione 5 della scomposizione).
- Limiti di frequenza configurabili per applicazione, quote giornaliere, statistiche d'uso: backlog
  della Fase 11 se emergono richieste.

## 4. Anti-obiettivi

- Un'applicazione che arriva, per qualunque strada, a permessi che chi l'ha creata non ha: creandola,
  modificandola, creando un token di un'applicazione più forte, o con un modulo che amministra
  identità (utenti, ruoli, applicazioni).
- Un token che vede dati di un altro tenant, i contatti personali di qualcuno, o numeri che i suoi
  permessi non lasciano vedere (`PersonalData`).
- Un token revocato, scaduto, o di un'applicazione sospesa o cancellata che funziona ancora anche
  per una sola richiesta.
- Il valore di un token nei log, nell'audit, nel `Debug`, in una risposta diversa da quella di
  creazione, in una query string o nel backup.
- Un tentativo a forza bruta sui token che non lascia traccia o non porta al blocco.
- Un'integrazione mal configurata che fa bloccare l'IP dal quale amministrano il pannello solo
  perché usa un token scaduto (§9.4).

## 5. Stato attuale

- v1 (pezzo 1): `crates/yggdrasil-server/src/api_v1/` con `V1_ROUTES`, `ApiError` (corpo unico),
  `ListQuery`/`ListResponse`/`Cursor`, `V1Query`/`V1Json`, `OpenApi` con `utoipa`, estrattori
  `V1Tenant { ctx, principal: TenantPrincipal, token }` (solo cookie `<slug>.<token>`) e
  `V1Platform`, guardia `v1_permission(module, level)`, inventario `PlatformRoute`. Test
  d'inventario in `tests/it/api_v1_inventory.rs`.
- Servizi: `services::contacts` (lista a pagine con `page`, dettaglio, crea, modifica, cancella,
  cancella molti, cerca per numero, export e import CSV, impostazioni; prende l'attore come
  `user: &str` per l'audit), `services::personal_contacts` (stesse funzioni per l'utente, più
  `me` e `settings_set`), `services::cdr` (`search` a pagine di 50, `export` in streaming con
  audit `cdr.export`, censura `censor` con `numbers_visible`), `services::actor::Actor`.
- REST di oggi da togliere: `contacts/rest.rs` (11 rotte), `personal/rest.rs` (12 rotte),
  `cdr/rest.rs` (1 rotta), `active_calls.rs` (2 rotte). Il pannello usa le server function, salvo
  cinque rotte REST che apre direttamente: `GET /{t}/contacts/export` e
  `GET /{t}/me/contacts/export` (link), `POST /{t}/contacts/import` e `POST /{t}/me/contacts/import`
  (XHR del file), `GET /{t}/cdr/export` (link). La TUI mostra un suggerimento con
  `GET /{tenant}/cdr/export`.
- Chiamate attive: `active_calls::calls_of_tenant` e `calls_with_tenants` usati anche da
  `ui_calls.rs` (pannello e TUI) e `ui_dashboard.rs`. Nessuna censura dei numeri oggi.
- Sicurezza: `security::Detector` conta le osservazioni per regola (`SipPassword`, `SipScan`,
  `WebLogin`, `ProvScan`) e decide il blocco; `report_login_failure` segnala un login web fallito
  (regola `WebLogin`, blocco `Web`). Stato in `AppState.security: SecurityShared` (`Default`).
- Catalogo del backup: `backup/catalog.rs`, `TENANT_INCLUDED` / `TENANT_EXCLUDED`.
- Moduli RBAC: 19, ultimo `Users`; seed delle ACL alla versione 9; `USER_MIGRATIONS` alla 3.
- `sha2`, `rand`, `base64` già dipendenze dirette di `yggdrasil-server`; `subtle` nel `Cargo.lock`
  (indiretta).

## 6. Regole di sicurezza delle applicazioni

### 6.1 Chi gestisce

Modulo RBAC nuovo **`Applications`** («Applicazioni»): `Elenco` vede l'elenco, `Lettura` il
dettaglio con i token (senza valori), `Scrittura` crea, modifica, sospende, cancella, crea e revoca
token. Seed 10: `Scrittura` a `tenant-admin`, `Nessuno` a `privacy-admin` **[scelta mia]**.

Come per utenti e ruoli (pezzo 1, §6.1), ogni scrittura chiede in più `Applications: Scrittura`
**propria** (dai ruoli, senza breakglass): chi è dentro solo per breakglass legge ma non crea
identità durature.

### 6.2 Permessi di un'applicazione

- Una lista di voci `{module, level}`, un livello per modulo; i moduli assenti valgono `Nessuno`.
- **Moduli mai concessi a un'applicazione**: `Users` e `Applications` **[scelta mia]**. Le
  identità del tenant le amministrano persone, con la loro traccia; un'applicazione con questi
  moduli potrebbe creare altre applicazioni o utenti e uscire dal proprio perimetro. Una richiesta
  che li contiene è 422 `validation` su `grants`.
- `PersonalData` e `CallRecordings` si concedono come gli altri moduli, con la regola §6.3: solo
  chi li ha (oggi il responsabile della privacy con anche `Applications: Scrittura`, ruolo che solo
  la piattaforma può assegnare) li dà a un'applicazione.
- I permessi valgono **da soli**: non dipendono da chi ha creato l'applicazione, né cambiano se
  quell'utente perde i suoi ruoli o viene cancellato **[scelta mia]**. `created_by` resta come
  informazione.
- I permessi si rileggono dal DB **a ogni richiesta**: una modifica, una sospensione o una revoca
  valgono dalla richiesta successiva **[scelta mia]**.

### 6.3 Concedere e agire

- Crea: ogni voce ≤ livello proprio dello stesso modulo (`grants_within` del pezzo 1).
- Modifica dei permessi: **sia le voci di prima sia quelle di dopo** ≤ livelli propri (come i
  ruoli, pezzo 1 §6.2).
- Ogni altra scrittura su un'applicazione esistente (nome, descrizione, sospensione, cancellazione,
  token nuovo, revoca) richiede che le sue voci attuali siano ≤ livelli propri: creare un token di
  un'applicazione più forte vorrebbe dire prenderne i permessi **[scelta mia]**.
- La piattaforma non gestisce le applicazioni del tenant in questo pezzo (§3).

### 6.4 Limiti

Al massimo **100** applicazioni per tenant e **5** token attivi (non revocati e non scaduti) per
applicazione: oltre, 409 `limit_reached` **[scelta mia]**. Cinque bastano per ruotare con calma
(vecchio e nuovo insieme) e per distinguere più installazioni dello stesso programma.

## 7. Applicazioni

### 7.1 Campi

| Campo | Regole |
|---|---|
| `id` | uuid v4 come stringa, generato dal server |
| `name` | 1-60 caratteri, unico nel tenant (indice unico) |
| `description` | facoltativa, ≤ 200 caratteri |
| `grants` | lista `{module, level}`, un modulo al più una volta, senza `Users` né `Applications` |
| `active` | `true` alla creazione; `false` sospende tutti i token senza revocarli |
| `created_at`, `updated_at` | gestiti dal server |
| `created_by` | nome d'attore di chi l'ha creata (`user_id`) |
| `tokens` | nel dettaglio: i token, con i campi di §8.2, mai il valore né l'hash |

Nella risorsa i `grants` escono per **tutti** i moduli concedibili, in ordine di `Module::ALL`
(come i ruoli), così chi legge non deve sapere che «assente» vuol dire `Nessuno`.

### 7.2 Cancellazione

Cancella l'applicazione e **tutti** i suoi token (anche revocati). Le voci d'audit restano con
l'id. Un token di un'applicazione cancellata non trova più l'applicazione: 401.

## 8. Token

### 8.1 Forma

`yggt_<slug>_<id>_<segreto>`:
- `yggt_` prefisso fisso (riconoscibile da chi cerca segreti finiti in un repository);
- `<slug>` del tenant: il tenant viene dalla credenziale, e lo slug non contiene `_`;
- `<id>`: 16 caratteri esadecimali minuscoli casuali, chiave del documento del token;
- `<segreto>`: 43 caratteri alfanumerici (`[A-Za-z0-9]`) da un generatore crittografico (≈ 256 bit).

La parte `yggt_<slug>_<id>` è il **prefisso** pubblico, mostrato negli elenchi per riconoscere un
token; il segreto non esce mai dopo la creazione **[scelta mia]**.

### 8.2 Conservazione

Collezione `app_tokens` nel DB del tenant: `_id` = `<id>`, `app_id`, `label` (facoltativa, ≤ 60),
`secret_hash` (SHA-256 del segreto, esadecimale), `created_at`, `created_by`, `expires_at`
facoltativa, `last_used_at` facoltativa, `revoked_at` e `revoked_by` facoltativi. Il valore del
token non si salva mai. Hash **SHA-256** e non argon2: il segreto ha 256 bit casuali, quindi un hash
lento non aggiunge sicurezza e costerebbe a ogni richiesta **[scelta mia]**. Confronto dell'hash a
tempo costante (`subtle`).

Nella risorsa: `id`, `label`, `prefix`, `created_at`, `created_by`, `expires_at`, `last_used_at`,
`revoked_at`, `status` (`active`, `expired`, `revoked`).

### 8.3 Creazione

`POST /api/v1/applications/{id}/tokens` con `label` e `expires_at` facoltativi (RFC 3339, nel
futuro: altrimenti 422 su `expires_at`). Risposta 201 con la risorsa del token **più** `value`, il
token intero, presente **solo** in questa risposta. Nessun limite massimo alla scadenza
**[scelta mia]**: un'integrazione di lunga durata ruota quando vuole; la scadenza serve a chi dà un
accesso temporaneo.

### 8.4 Revoca

`DELETE /api/v1/applications/{id}/tokens/{token_id}`: scrive `revoked_at` e `revoked_by`; 204. Il
token resta nell'elenco come `revoked` (traccia) finché l'applicazione esiste. Revocare un token già
revocato è 204 senza nuova voce d'audit.

### 8.5 Ultimo uso

`last_used_at` si aggiorna alla prima richiesta accettata e poi **al più una volta al minuto** per
token (memoria del processo), per non scrivere nel DB a ogni richiesta **[scelta mia]**.

## 9. Ingresso Bearer e limiti

### 9.1 Estrattore

L'ingresso della v1 diventa:

```text
V1Tenant { ctx: TenantContext, caller: V1Caller }
enum V1Caller {
    Session { principal: TenantPrincipal, token: String },   // cookie del pannello
    Application(AppPrincipal),                                // Bearer di un'applicazione
}
AppPrincipal { app_id, app_name, token_id, grants }
V1User { ctx, principal, token }   // solo sessione: rotte /me/* e quelle di utenti e ruoli
```

- `Authorization: Bearer …` presente: vale solo lui. Se non è valido la risposta è 401 anche se il
  cookie è valido (nessun ripiego silenzioso) **[scelta mia]**.
- Lettura del token: forma (§8.1), slug valido, tenant esistente e **attivo**, documento del token
  per `_id`, hash uguale, non revocato, non scaduto, applicazione esistente e attiva.
- Controllo d'origine (`Sec-Fetch-Site`) solo per la sessione: il Bearer non è una credenziale che
  il browser allega da solo **[scelta mia]**.
- `Yggdrasil-Tenant` come nel pezzo 1: se presente e diverso dallo slug del token, 403
  `tenant_mismatch`.
- Le rotte `/api/v1/platform/...` accettano solo la sessione della piattaforma: un Bearer è 401.
- Le rotte `/api/v1/me/*` e quelle di utenti e ruoli usano `V1User`: con un Bearer 403
  `user_required`. Per utenti e ruoli la guardia (§6.2, moduli mai concessi) dà già 403; per le
  rotte `me` è `V1User` a rifiutare.
- Le server function `/api/<nome>`, le pagine e le rotte interne del pannello (§12) ignorano il
  Bearer: solo cookie.
- Un token non si legge mai dalla query string.

### 9.2 Permessi

La guardia `v1_permission(module, level)` chiede a `V1Caller` il livello: per la sessione quello
effettivo (breakglass compreso, come oggi), per un'applicazione quello dei suoi `grants`. Lo stesso
livello decide la vista dei dati nei servizi (per esempio `numbers_visible` è
`PersonalData: Lettura` del chiamante).

### 9.3 Errori dell'ingresso

| Caso | Stato e codice |
|---|---|
| Bearer malformato, tenant inesistente o sospeso, token inesistente, segreto sbagliato | 401 `unauthenticated` |
| Token scaduto | 401 `token_expired` |
| Token revocato | 401 `token_revoked` |
| Applicazione sospesa | 401 `application_disabled` |
| Applicazione cancellata | 401 `unauthenticated` |
| Bearer su una rotta solo per l'utente | 403 `user_required` |
| Oltre la frequenza | 429 `rate_limited`, intestazione `Retry-After` |

I tre codici specifici si danno **solo** se il segreto è giusto: chi ha il token vero merita di
sapere perché non funziona, chi prova a indovinare vede sempre `unauthenticated`
**[scelta mia]**. Ogni 401 porta `WWW-Authenticate: Bearer`.

### 9.4 Token sbagliati e blocco

Ogni 401 `unauthenticated` dovuto a un Bearer (malformato, sconosciuto, segreto sbagliato, tenant
inesistente) è un'osservazione nuova `Observation::ApiToken(ip)` per il rilevatore, contata con la
**regola `WebLogin`** esistente (stessa soglia, stessa finestra, stesso blocco `Web`), con sorgente
`api` fra gli eventi della pagina «Sicurezza» **[scelta mia]**. I tre 401 con segreto giusto
(scaduto, revocato, applicazione sospesa) **non** contano: non sono tentativi di indovinare, e un
programma dimenticato con un token scaduto non deve far bloccare l'IP dell'ufficio (anti-obiettivo
§4). Le reti fidate restano escluse come per ogni regola.

### 9.5 Limitazione di frequenza

Per token: secchiello da **60** richieste che si riempie di **10 al secondo** (600 al minuto a
regime). Oltre: 429 `rate_limited` con `Retry-After` in secondi interi (≥ 1). Lo stato è nella
memoria del processo (dentro `SecurityShared`, che ha già `Default`), si azzera al riavvio, e tiene
al massimo 10.000 token (oltre, si scartano quelli fermi da più tempo) **[scelta mia]**. La
sessione del pannello non ha limiti nuovi in questo pezzo. Un 429 non conta per il blocco.

### 9.6 Credenziale corrente

`GET /api/v1/credential` (qualunque credenziale del tenant, nessun permesso di modulo): `kind`
(`session` o `application`), per la sessione `user_id` e `username`, per l'applicazione
`application: {id, name}` e `token: {id, prefix, expires_at}`, e sempre `permissions` (livello
effettivo per ogni modulo). È la prima chiamata di un integratore per verificare il token
**[scelta mia]**; `GET /api/v1/me` resta della sola sessione (pezzo 1).

## 10. API v1: applicazioni

| Metodo e percorso | Permesso | Cosa |
|---|---|---|
| `GET /api/v1/applications` | Applications: Elenco | elenco (filtri `q` su nome e descrizione, `active`), cursore sul nome |
| `POST /api/v1/applications` | Applications: Scrittura | crea (`name`, `description`, `grants`) |
| `GET /api/v1/applications/{id}` | Applications: Lettura | dettaglio con i token |
| `PATCH /api/v1/applications/{id}` | Applications: Scrittura | `name`, `description`, `grants`, `active` |
| `DELETE /api/v1/applications/{id}` | Applications: Scrittura | cancella con i token |
| `POST /api/v1/applications/{id}/tokens` | Applications: Scrittura | crea un token (§8.3) |
| `DELETE /api/v1/applications/{id}/tokens/{token_id}` | Applications: Scrittura | revoca (§8.4) |
| `GET /api/v1/credential` | qualunque credenziale | §9.6 |

`GET /api/v1/permissions/modules` (pezzo 1) aggiunge a ogni modulo il campo
`grantable_to_applications` (falso per `Users` e `Applications`): aggiunta compatibile.

## 11. API v1: risorse migrate

Convenzioni del pezzo 1 per tutto: JSON, errore unico, `limit` e `cursor`, `POST` 201 con la
risorsa, `PATCH` sui campi presenti, `DELETE` 204, date RFC 3339 in UTC.
Un `cursor` illeggibile (non base64url o con una chiave che non è dell'elenco) è 400
`validation` con field `cursor` su ogni rotta a cursore.

### 11.1 Rubrica condivisa (`Contacts`)

| Metodo e percorso | Permesso | Cosa |
|---|---|---|
| `GET /api/v1/contacts` | Contacts: Elenco | elenco (`q`), voci senza email né note |
| `POST /api/v1/contacts` | Contacts: Scrittura | crea; risposta con `duplicates` |
| `GET /api/v1/contacts/{id}` | Contacts: Lettura | dettaglio (email, note, `e164`) |
| `PATCH /api/v1/contacts/{id}` | Contacts: Scrittura | modifica i campi presenti; con `duplicates` |
| `DELETE /api/v1/contacts/{id}` | Contacts: Scrittura | cancella |
| `POST /api/v1/contacts/bulk-delete` | Contacts: Scrittura | `{"ids": [...]}` (≤ 1000) → `{"deleted": n}` |
| `GET /api/v1/contacts/lookup` | Contacts: Elenco | `?number=` → `{"match": {id, label} \| null, "name"}` |
| `GET /api/v1/contacts/export` | Contacts: Lettura | CSV (`text/csv`, `?q=`), audit `contacts.export` |
| `POST /api/v1/contacts/import` | Contacts: Scrittura | corpo `text/csv` ≤ 5 MiB, `?mode=&dry_run=` |
| `GET /api/v1/contacts/settings` | Contacts: Lettura | impostazioni del nome del chiamante |
| `PUT /api/v1/contacts/settings` | Contacts: Scrittura | le sostituisce |

- Elenco a cursore su `(sort_key, _id)`, lo stesso ordine di oggi; niente `total` né `page`.
- Import: con `dry_run=true` 200 con il rapporto; senza, se il rapporto ha errori non si applica
  nulla (come oggi) e la risposta è 422 `import_rejected` con le righe in `error.rows`; oltre 5 MiB
  413 `validation` su `file`; corpo vuoto 422 su `file`. Il rapporto è JSON (convenzioni v1).
- La vecchia `PUT /{t}/contacts/{id}` era già parziale: nella v1 diventa `PATCH`.

### 11.2 Contatti e scelte personali (solo sessione)

| Metodo e percorso | Cosa |
|---|---|
| `GET /api/v1/me/contacts`, `POST /api/v1/me/contacts` | elenco (`q`, cursore) e creazione |
| `GET`, `PATCH`, `DELETE /api/v1/me/contacts/{id}` | dettaglio, modifica, cancellazione |
| `POST /api/v1/me/contacts/bulk-delete` | cancella più contatti propri |
| `POST /api/v1/me/contacts/delete-all` | cancella tutti i propri contatti |
| `GET /api/v1/me/contacts/lookup` | cerca un numero fra i propri contatti |
| `GET /api/v1/me/contacts/export` | CSV dei propri contatti |
| `POST /api/v1/me/contacts/import` | corpo `text/csv` ≤ 1 MiB, `?mode=&dry_run=` |
| `GET /api/v1/me/settings` | scelte personali (`caller_name`, `phone_directory`) e `phone_directory_last` |
| `PATCH /api/v1/me/settings` | cambia le scelte presenti |

Tutte `SelfRoute` con `V1User`: il proprietario è sempre l'utente della sessione, mai un parametro;
un id non proprio, inesistente o malformato dà lo stesso 404. Un'applicazione riceve 403
`user_required` (Ruling della scomposizione: le applicazioni non leggono i personali). Il
`GET /{t}/me` di oggi si divide fra `GET /api/v1/me` (pezzo 1: utente, interno legato, permessi) e
`GET /api/v1/me/settings` (scelte) **[scelta mia]**.

### 11.3 Storico chiamate (`Cdr`)

| Metodo e percorso | Permesso | Cosa |
|---|---|---|
| `GET /api/v1/cdr` | Cdr: Lettura | ricerca, dal più recente, a cursore |
| `GET /api/v1/cdr/{id}` | Cdr: Lettura | un record con il percorso (`steps`) |
| `GET /api/v1/cdr/export` | Cdr: Lettura | CSV in streaming, stessi filtri, ≤ 100.000 righe |

- Filtri: `number`, `from` e `to` (**istanti RFC 3339**, `from` compreso, `to` escluso),
  `direction` (`inbound`, `outbound`, `internal`), `outcome` (i valori salvati). Una data non
  RFC 3339 è 400 `validation` sul campo **[scelta mia]**: il pannello continua a usare le date
  `AAAA-MM-GG` nel fuso del tenant, ma la v1 segue la convenzione delle date in UTC.
- Cursore su `(started_at, _id)` decrescenti; nessun `skip`.
- Censura: la stessa di oggi (`services::cdr::censor`), con `numbers_visible` =
  `PersonalData: Lettura` del chiamante; senza, la ricerca per numero guarda solo gli interni.
- Risorsa: il record censurato con date RFC 3339 e durate in millisecondi; `search_numbers` e
  `search_extensions` non escono mai. Il dettaglio aggiunge `steps`.
- Export: oltre 100.000 righe 422 `validation`; voce d'audit `cdr.export` con l'attore della
  credenziale, come oggi.

### 11.4 Chiamate attive (`ActiveCalls`)

| Metodo e percorso | Permesso | Cosa |
|---|---|---|
| `GET /api/v1/calls/active` | ActiveCalls: Elenco | canali del tenant |
| `GET /api/v1/platform/calls/active` | sessione della piattaforma | tutti i canali, ciascuno con il tenant |

- Risposta `{"available": bool, "items": [...], "next_cursor": null | "..."}`: con ARI non
  raggiungibile `available` è `false` e `items` vuoto (come oggi). Cursore su `channel_id`
  dell'istantanea; `limit` come ogni collezione.
- Voce: `channel_id`, `endpoint`, `caller`, `connected`, `state`, `started_at` (RFC 3339);
  per la piattaforma anche `tenant`.
- **Censura nuova**: senza `PersonalData: Lettura` un `caller` o `connected` con 7 o più cifre
  (numero esterno) esce mascherato con `mask_number`, come nello storico. Vale per v1, pannello e
  TUI, perché la logica passa in un servizio `services::active_calls` condiviso **[scelta mia]**.
  La piattaforma vede i numeri completi (non ha il concetto di `PersonalData`, come oggi).

## 12. Rotte vecchie tolte e rotte interne del pannello

Tolte: tutte le rotte di `contacts/rest.rs`, `personal/rest.rs`, `cdr/rest.rs` e `active_calls.rs`
salvo le cinque che il pannello apre direttamente, che restano **dove sono**, con la sola sessione
e i loro permessi di oggi (convenzioni della scomposizione, ultimo punto):

| Rotta interna | Chi la usa |
|---|---|
| `GET /{tenant}/contacts/export` | link «Esporta» della rubrica |
| `POST /{tenant}/contacts/import` | caricamento del file della rubrica |
| `GET /{tenant}/me/contacts/export` | link «Esporta» dei contatti personali |
| `POST /{tenant}/me/contacts/import` | caricamento del file dei personali |
| `GET /{tenant}/cdr/export` | link «Esporta in CSV» dello storico |

Si dichiarano con un tipo d'inventario nuovo `PanelRoute { route, reason }` (in `yggdrasil-acl`),
accanto alla loro `PermissionDeclaration` o `SelfRoute`. Il test d'inventario verifica che ogni
`PanelRoute` esista nel router dell'applicazione e che rifiuti un Bearer valido (401). Il modulo
che le serve si chiama `panel_files.rs` (le cinque rotte, sugli stessi servizi della v1)
**[scelta mia]**; `contacts/rest.rs`, `personal/rest.rs`, `cdr/rest.rs` e il router di
`active_calls.rs` spariscono. Le funzioni `calls_of_tenant` e `calls_with_tenants` passano in
`services::active_calls`.

Il suggerimento della TUI per l'esportazione dello storico diventa
`GET /api/v1/cdr/export?...` con le date RFC 3339.

## 13. Pannello web (solo componenti e blocchi rust-ui, a tutta larghezza)

- **Applicazioni** (menu del tenant, gruppo «Utenti e ruoli», con `Applications: Elenco`): tabella
  con nome, stato (attiva o sospesa), riassunto dei permessi (numero di moduli concessi), token
  attivi, ultimo uso; ricerca; azioni su riga secondo §6 (quelle non permesse non compaiono).
- **Scheda dell'applicazione**: nome, descrizione, editor dei permessi con una riga per modulo
  concedibile (lo stesso componente dei ruoli del pezzo 1; livelli sopra i propri disabilitati con
  spiegazione), interruttore «Attiva».
- **Token** nella scheda: tabella con etichetta, prefisso, stato, creato, scade, ultimo uso, azione
  «Revoca» con conferma; pulsante «Nuovo token» con etichetta e scadenza facoltativa; dialogo che
  mostra il token **una volta**, con copia e l'avviso che non si potrà rivedere.
- **Sicurezza**: la pagina degli eventi riconosce la sorgente `api` («API»).
- I link e l'XHR del pannello per export e import non cambiano (§12).

Il pannello usa server function sui servizi, non la v1 (decisione 3 della scomposizione).

## 14. TUI

Stesse funzioni del pannello e stesse regole: schermata «Applicazioni» (elenco, scheda con permessi
e token, nuovo token con il valore mostrato una volta, revoca, sospensione, cancellazione).
Operazioni nuove in `protocol.rs` (aggiornare il conteggio di
`op_name_is_the_wire_tag_for_every_variant`). La vista delle chiamate attive mostra i numeri
mascherati come il pannello (§11.4).

## 15. Servizi

- `services::applications`: regole di §6-§8 (crea, modifica, sospende, cancella, token, revoca,
  elenco, dettaglio) e `authenticate_token(state, raw) -> Result<AppPrincipal, TokenRejection>`
  (forma, tenant, hash, stato) usato solo dall'estrattore v1.
- `services::api_limits`: secchielli per token e registro dell'ultimo uso (§8.5, §9.5), puro e
  testabile con un orologio iniettato.
- `services::active_calls`: istantanea del tenant e della piattaforma con la censura di §11.4.
- `services::contacts`, `services::personal_contacts`, `services::cdr`: pagine a cursore accanto a
  quelle a numero (il pannello continua a usare le sue), dettaglio di un record dello storico.
- L'attore dei servizi resta una stringa per l'audit: `user_id` per la sessione,
  `applicazione:<id>` per un token (`V1Caller::audit_name`).

## 16. Audit

Azioni nuove del tenant: `application.create`, `application.update`, `application.disable`,
`application.enable`, `application.delete`, `application.token_create`,
`application.token_revoke`. Soggetto: il nome dell'applicazione; per `application.update` anche i
livelli di prima e di dopo quando cambiano; per i token `<nome>: <id del token>` con l'etichetta,
**mai** il valore, il segreto né l'hash.

Ogni scrittura fatta con un token (rubrica, import, export della rubrica e dello storico) scrive le
voci di oggi con attore `applicazione:<id>`. Nessuna voce nuova per le letture, salvo gli export già
registrati oggi.

## 17. Modello dati, migrazioni, backup

- `USER_MIGRATIONS` versione 4: collezioni `applications` (indice unico `name_1`) e `app_tokens`
  (indice `app_id_1`).
- Seed ACL 10: modulo `Applications` (§6.1). `Module::ALL` passa a 20.
- Backup: `applications` e `app_tokens` in `TENANT_INCLUDED`. Nei token c'è solo l'hash: un
  ripristino rimette in funzione i token attivi al momento del backup, e solo quelli **[scelta mia]**
  (un'integrazione non va riconfigurata dopo un ripristino; un token revocato dopo il backup va
  revocato di nuovo, come una password cambiata dopo il backup).
- Nessuna collezione nuova per i limiti: stanno in memoria (§9.5).

## 18. Prova end-to-end: sezione f4b

Su debian-12 e alpine-3.22, dopo la `f4a`, chiedendo solo la `16c` (`[f4b]=16c` in `e2e_select`):
1. Dal login dell'amministratore: crea l'applicazione «Gestionale» con `Contacts: Scrittura`,
   `Cdr: Lettura`, `ActiveCalls: Elenco`; un'applicazione con `PersonalData: Lettura` o con `Users`
   è 403 o 422 (scalata e moduli mai concessi).
2. Crea un token: il valore compare solo nella risposta di creazione; il dettaglio mostra prefisso,
   stato `active`, nessun valore.
3. Con il token e `curl`: `GET /api/v1/credential` (applicazione e permessi); scrive, legge, cerca
   ed elimina un contatto; import in prova e reale di un CSV; export della rubrica; ricerca nello
   storico con cursore, dettaglio di un record, export CSV con numeri mascherati; chiamate attive
   durante una chiamata SIPp (2 canali) e con i numeri esterni mascherati.
4. Con il token: 403 `forbidden` su `GET /api/v1/users` e `GET /api/v1/applications`, 403
   `user_required` su `GET /api/v1/me/contacts` e `GET /api/v1/me`; 401 sulle rotte della
   piattaforma e sulle rotte interne del pannello (§12).
5. `Yggdrasil-Tenant: beta` con il token di acme: 403 `tenant_mismatch`; i dati di beta non
   compaiono mai.
6. Rotazione: secondo token, il primo revocato → 401 `token_revoked` subito, il secondo funziona.
   Token con scadenza vicina → dopo la scadenza 401 `token_expired`. Applicazione sospesa → 401
   `application_disabled`; riattivata → di nuovo 200.
7. Frequenza: una raffica oltre il secchiello dà 429 con `Retry-After`.
8. Token sbagliati: da un IP non fidato (relay), oltre la soglia `WebLogin` l'IP viene bloccato;
   l'evento `api` compare nella pagina «Sicurezza»; il blocco si toglie. Un token scaduto ripetuto
   oltre la soglia **non** blocca.
9. Pannello e TUI: pagina «Applicazioni» e schermata TUI con lo stesso elenco e gli stessi esiti
   di permessi.
10. Audit e riservatezza: voci `application.*` presenti e scritture fatte col token con attore
    `applicazione:<id>`; il valore del token e il segreto non compaiono nel log del servizio,
    nell'audit né nel backup del tenant.

Conversioni: le sezioni `16c`, `16l`, `16r` (chiamate attive e export dello storico), `16t`
(rubrica), `16u` (contatti e scelte personali), `16v` (scelte personali e contatti) e `f4a` (un
contatto e una scelta personale) passano alla v1 con la sessione, con gli stessi controlli di oggi;
i link del pannello (§12) restano provati dove già lo erano.

## 19. Documenti

README (applicazioni, token, rotazione, limiti, risorse della v1, rotte interne del pannello),
packaging/README (sezione `f4b`, conversioni), JOURNAL, STATE (prossima azione: pezzo 3), roadmap
(Fase 4: pezzo 2 chiuso).

## 20. Lasciato a chi costruisce

Disposizione esatta dei moduli del codice, forma esatta delle strutture Rust e degli schemi
`utoipa`, testi esatti dell'interfaccia, struttura dati del secchiello, nomi dei test non elencati
nel piano, ordine dei campi nelle risposte.

## 21. Approcci considerati

### 21.1 Come il token porta il tenant

| | Cosa | Pro | Contro |
|---|---|---|---|
| **A** | slug nel token (`yggt_<slug>_<id>_<segreto>`) | nessuna collezione nel DB di controllo; stesso schema del cookie del pezzo 1 | il token dice a quale tenant appartiene |
| B | indice `token id → tenant` nel DB di controllo | token senza informazioni | una scrittura in due DB a ogni creazione e revoca; un backup di tenant non lo ricostruisce |
| C | provare ogni tenant | nessun dato in più | costo lineare nei tenant a ogni richiesta, oracolo sui tempi |

Scelta: **A** (lo slug non è un segreto: compare già nell'URL del pannello).

### 21.2 Dove contare i token sbagliati

| | Cosa | Pro | Contro |
|---|---|---|---|
| **A** | regola `WebLogin` esistente, sorgente `api` | nessuna impostazione nuova, stessa pagina, stesso blocco | soglia condivisa con i login del pannello |
| B | regola nuova `ApiToken` con soglia propria | soglie separate | impostazioni, migrazione delle impostazioni di sicurezza, pagina, TUI e controlli di `check-security` da estendere |

Scelta: **A**; la regola nuova è un'aggiunta compatibile se servirà.

### 21.3 Dimensione del pezzo

| | Cosa | Pro | Contro |
|---|---|---|---|
| **A** | un solo pezzo, 10 task, con parallelismo | una sola prova `f4b` copre il caso d'uso intero (token che legge e scrive le risorse) | branch più lungo |
| B | 2a (applicazioni e Bearer) e 2b (risorse) | branch più corti | la prova di 2a non avrebbe risorse da leggere con il token oltre a `credential`; due giri di prove complete |

Scelta: **A**.

## 22. Scelte prese in autonomia

1. Ruling: modulo RBAC nuovo `Applications`, non sotto `Users` — un ruolo può dare la gestione
   delle integrazioni senza quella delle persone — costo: un modulo in più nel catalogo e nel seed.
2. Ruling: `Users` e `Applications` mai concessi a un'applicazione — un'applicazione non deve
   creare identità né allargare il proprio perimetro — costo: un'integrazione che crea utenti (per
   esempio da un gestionale HR) aspetta i token personali del pezzo 10 o una decisione futura.
3. Ruling: permessi dell'applicazione indipendenti da chi l'ha creata — l'applicazione è del
   tenant, non di una persona; legarli al creatore la romperebbe alla sua uscita — costo: chi
   toglie i permessi a un amministratore deve rivedere a mano le applicazioni che ha creato.
4. Ruling: ogni scrittura su un'applicazione, token compresi, chiede voci ≤ livelli propri —
   creare un token di un'applicazione più forte equivale a prenderne i permessi — costo: un
   amministratore non revoca il token di un'applicazione privacy; lo fa chi ha quei permessi.
5. Ruling: slug del tenant nel token — stesso schema del cookie, nessun indice globale — costo:
   chi vede un token sa di quale tenant è (lo slug non è un segreto).
6. Ruling: SHA-256 del segreto e confronto a tempo costante — 256 bit casuali non si indovinano,
   argon2 a ogni richiesta costerebbe CPU — costo nullo per la sicurezza.
7. Ruling: Bearer presente e invalido = 401 anche con un cookie valido — nessun ripiego silenzioso
   che nasconda un token rotto — costo: un client che manda entrambi deve mandare un token giusto.
8. Ruling: codici `token_expired`, `token_revoked`, `application_disabled` solo con il segreto
   giusto, e non contati per il blocco — chi ha il token vero va aiutato, chi indovina non impara
   nulla; un'integrazione dimenticata non blocca l'ufficio — costo: un token rubato e poi revocato
   può essere provato senza arrivare al blocco (ma non funziona).
9. Ruling: token sbagliati contati dalla regola `WebLogin` — nessuna impostazione nuova — costo:
   la soglia è condivisa con i login del pannello.
10. Ruling: secchiello da 60 con 10 al secondo per token, in memoria — nessuna scrittura per
    richiesta, nessuna dipendenza nuova — costo: limiti azzerati a ogni riavvio e non condivisi
    fra processi (il prodotto ha un solo processo).
11. Ruling: `last_used_at` al più una volta al minuto — evita una scrittura per richiesta — costo:
    l'ultimo uso mostrato può essere indietro di un minuto.
12. Ruling: al massimo 5 token attivi per applicazione e 100 applicazioni per tenant — bastano
    per ruotare e tengono piccoli elenco e memoria — costo: chi ne vuole di più cancella o revoca.
13. Ruling: nessun limite massimo alla scadenza dei token — la rotazione è del gestore — costo: un
    token senza scadenza vive finché qualcuno lo revoca (visibile con `last_used_at`).
14. Ruling: `GET /api/v1/credential` per ogni credenziale, `GET /api/v1/me` solo per la sessione —
    l'integratore verifica il token senza cambiare la forma di `me` — costo: una rotta in più.
15. Ruling: le cinque rotte di export e import del pannello restano dove sono, in `panel_files.rs`,
    dichiarate come `PanelRoute` — il browser non manda il Bearer su un link, e il pannello non
    passa per la v1 — costo: due superfici per gli stessi servizi.
16. Ruling: date dello storico nella v1 solo RFC 3339 con `to` escluso — convenzione della v1;
    il pannello tiene le date del fuso del tenant — costo: chi vuole «un giorno» calcola i due
    istanti.
17. Ruling: censura dei numeri esterni anche nelle chiamate attive, su v1, pannello e TUI — stessa
    regola dello storico, logica in un servizio — costo: l'amministratore del tenant senza
    `PersonalData` vede mascherati i numeri esterni nella pagina «Chiamate» (come già nello
    storico).
18. Ruling: `GET /{t}/me` diviso fra `GET /api/v1/me` e `GET /api/v1/me/settings` — `me` resta
    l'identità, le scelte hanno la loro risorsa con `PATCH` — costo: due chiamate per chi vuole
    entrambe le cose.
19. Ruling: il ripristino di un backup rimette in funzione i token attivi al momento del backup —
    il backup salva il tenant com'era, le integrazioni ripartono — costo: un token revocato dopo il
    backup va revocato di nuovo dopo il ripristino (scritto nel README).
20. Ruling: un pezzo solo, non 2a e 2b — la prova del caso d'uso intero ha bisogno di entrambe le
    metà — costo: un branch con 10 task.
