# Webhook (Fase 4, pezzo 9) — spec

Data: 2026-12-13. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 9 — Webhook», le «Convenzioni della v1» e le «Regole comuni a tutti i pezzi». Modello degli
eventi: spec del pezzo 3 (`docs/superpowers/specs/2026-12-10-phase4-events-design.md`, §6 e §9),
che questa spec non cambia. Modello delle applicazioni e delle loro regole di scrittura: spec del
pezzo 2 (`docs/superpowers/specs/2026-12-09-phase4-apps-tokens-design.md`, §6-§8, §13-§16). Forma,
regole delle rotte e mappatura degli errori: spec di 7a (§6), 7b, 8a e 8b, riprese senza
ripeterle dove non cambiano. Parte da `develop` dopo il merge di 8b (`8963b66`) e i commit di
questa spec e del suo piano; branch `feat/phase4-webhooks`. Migrazione degli utenti **5**
(`USER_MIGRATIONS`), nessun seed delle ACL, nessun modulo RBAC nuovo, nessuna ADR. Sezione di
prova nuova **f4k**.

Conteggio (§32): **12 rotte v1** (10 del tenant, 2 della piattaforma), nessuna rotta vecchia da
togliere, 8 task. Sotto le soglie (~25 rotte, ~10 task): **il pezzo 9 non si divide** (Ruling 1).

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta nostra]** e raccolte in fondo (§33) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Con il pezzo 3 un programma riceve gli eventi del centralino solo se tiene aperto un WebSocket:
un CRM ospitato altrove, una funzione serverless o un automatismo che si sveglia a richiesta non
possono farlo. La scomposizione promette, all'uscita della fase (punto 4), che anche «un webhook
riceve squillo, risposta, attesa, trasferimento e fine, solo per il tenant e con i dati che i
permessi lasciano vedere».

Alla fine del pezzo l'amministratore del tenant, dalla scheda di un'applicazione (API, pannello o
TUI), registra un URL HTTPS, sceglie i tipi di evento e riceve **una volta sola** il segreto;
il centralino manda a quell'URL ogni evento sottoscritto con la stessa busta del WebSocket,
firmato con HMAC e una marca temporale, ritenta con attese crescenti se il destinatario non
risponde, sospende il webhook dopo errori ripetuti e tiene il registro delle ultime consegne,
visibile da API, pannello e TUI. Il centralino non diventa uno strumento per raggiungere la rete
interna (SSRF): solo indirizzi pubblici, salvo le reti interne che l'amministratore della
piattaforma apre in modo esplicito per un tenant.

Successo: uno sviluppatore registra `https://crm.example.com/hooks/pbx` con `call.*`, riceve il
`webhook.ping` di prova e lo verifica con una libreria «Standard Webhooks» qualsiasi; poi riceve
la chiamata in arrivo con il numero mascherato se l'applicazione non ha `PersonalData: Lettura`,
con lo stesso `id` che ritrova in `GET /api/v1/cdr/{id}`; spegne il suo server per un'ora e alla
riaccensione riceve gli eventi persi; nel registro vede tentativi, codici HTTP ed esiti.

## 2. Obiettivi

1. **Sottoscrizioni per applicazione** (§8): URL, descrizione, tipi di evento (stessi nomi e
   stesse famiglie del WebSocket), segreto generato dal server e mostrato una volta, accesa o
   spenta, sospensione automatica.
2. **Consegna firmata** (§9): corpo = busta del pezzo 3, intestazioni e firma nel formato
   **Standard Webhooks** (`webhook-id`, `webhook-timestamp`, `webhook-signature` con HMAC-SHA256),
   rotazione del segreto con un periodo in cui valgono il vecchio e il nuovo.
3. **Motore delle consegne** (§10): consegne salvate in MongoDB (sopravvivono a un riavvio),
   almeno una volta, tentativi con attesa crescente (8 tentativi in circa 21 ore), limiti di
   concorrenza e di coda, sospensione dopo 10 consegne fallite di fila.
4. **Stessi eventi e filtri del pezzo 3** (§8.3): solo gli eventi del tenant, solo i tipi che i
   permessi dell'applicazione concedono **al momento della consegna**, vista dei numeri secondo
   `PersonalData: Lettura` dell'applicazione.
5. **Rete in uscita sicura** (§11): niente loopback, link-local, multicast; reti private solo se
   la piattaforma le apre per quel tenant; controllo sugli indirizzi risolti a ogni connessione
   (contro il *DNS rebinding*), nessun redirect, nessun proxy d'ambiente, certificati verificati,
   tempi massimi.
6. **Registro delle consegne** (§12.6-§12.8): elenco a cursore, dettaglio con i tentativi, corpo
   visibile solo a chi può vedere quei dati, nuovo tentativo a mano, prova (`ping`).
7. **Rotte v1** (§12, §13) con le convenzioni, `#[utoipa::path]`, `PermissionDeclaration` o
   `PlatformRoute`, test 200/401/403, audit (§16).
8. **Pannello e TUI** (§20, §21): sezione «Webhook» nella scheda dell'applicazione, pagina del
   webhook con il registro, reti interne dei webhook nella sicurezza della piattaforma; solo
   componenti e blocchi rust-ui.
9. **Prova end-to-end f4k** (§25) su debian-12 e alpine-3.22 con un destinatario Python nel
   container dei telefoni.

## 3. Non obiettivi (questo pezzo)

- **Gestione dei webhook da parte dell'applicazione stessa** con il suo token: i webhook li
  gestiscono le persone con `Applications: Scrittura` (Ruling 5). Backlog della Fase 11 se un
  integratore lo chiede.
- **Intestazioni personalizzate, autenticazione HTTP del destinatario, certificato client
  (mTLS)**: la firma è l'autenticazione. Backlog.
- **Proxy in uscita** configurabile per i webhook: oggi nessun proxy (Ruling 14). Backlog.
- **Ordine garantito** delle consegne e consegna «esattamente una volta»: la consegna è almeno
  una volta, senza ordine; il destinatario deduplica su `webhook-id` e ordina con `at` e l'`id`
  della busta (§10.1).
- **Eventi nuovi**: il catalogo resta quello di `events::catalog::CATALOG` (nove tipi). Il solo
  tipo in più, `webhook.ping`, esce solo dalla prova (§9.5) e non si sottoscrive.
- **Avviso per email** all'amministratore quando un webhook viene sospeso: backlog (oggi audit,
  log e stato visibile in pannello e TUI).
- **Webhook della piattaforma** (eventi di tutti i tenant): nessuno, come il WebSocket (§3 del
  pezzo 3).
- **Rivelare di nuovo un segreto**: non si può; si ruota (§8.5).
- **Token personali** (pezzo 10) e **Web CTI** (pezzo 11).
- Le voci del backlog della Fase 11 lasciate dai pezzi 1-8b restano nel backlog.

## 4. Anti-obiettivi

- Un evento consegnato al webhook di un altro tenant, o con un numero esterno in chiaro a
  un'applicazione senza `PersonalData: Lettura`, anche in un nuovo tentativo dopo un cambio dei
  permessi.
- Un tipo di evento consegnato dopo che l'applicazione ha perso il permesso che lo protegge, o
  mentre l'applicazione è sospesa.
- Una richiesta del centralino verso `127.0.0.0/8`, `::1`, `169.254.0.0/16` (metadati dei
  cloud), `fe80::/10`, multicast, o verso una rete privata che la piattaforma non ha aperto per
  quel tenant: né per un URL scritto con l'IP, né per un nome che risolve lì, né dopo un redirect,
  né tramite un proxy dell'ambiente, né con un nome che cambia risoluzione fra il controllo e la
  connessione.
- Il segreto in una risposta JSON (salvo creazione e rotazione), in un log, nell'audit, in un
  `Debug`, in un messaggio d'errore, nel registro delle consegne.
- La query string dell'URL (spesso porta un token del destinatario) in un log o nell'audit.
- Un destinatario lento o fermo che fa crescere la memoria del server, blocca gli altri webhook
  o rallenta il bus degli eventi, il registro chiamate o il WebSocket.
- Un messaggio d'errore della v1 con il testo di `reqwest`, `hyper`, `rustls` o di MongoDB: il
  dettaglio va nel log, al client un codice nostro (§14).
- Un webhook che continua a tentare per sempre verso un destinatario morto.

## 5. Stato attuale

Verificato nel codice il 2026-12-13 (HEAD `8963b66`):

- **Nessun codice di webhook** e nessuna richiesta HTTP verso indirizzi scelti dai tenant: le
  sole richieste in uscita sono verso ARI (loopback, `yggdrasil-ari`), il download di Asterisk
  (`yggdrasil-asterisk-supervisor`) e GitHub (`yggdrasil-updater`), tutte con `reqwest` 0.13.5.
- **`reqwest` 0.13** è nel workspace (`reqwest = "0.13"`), con TLS `rustls` e
  `rustls-platform-verifier` (archivio dei certificati del sistema, come l'aggiornamento); in
  `yggdrasil-server` è oggi solo dipendenza di sviluppo (feature `json`). **`hmac` 0.12.1** è già
  nel `Cargo.lock` (con `digest` 0.10, la stessa di `sha2` 0.10.9 del workspace); `base64` 0.23,
  `uuid` v4, `rand` 0.8, `subtle` sono già dipendenze del server.
- **Bus degli eventi** (`events::bus::EventBus`, in `ServicesShared`, `state.services.events()`):
  `subscribe()` dà un `broadcast::Receiver<Arc<PublishedEvent>>` (capacità 4096) con, per ogni
  evento, `seq`, `id` (`<boot>-<seq>`), `tenant` (slug), `kind` e le due buste già serializzate
  `full` e `masked` (`Arc<str>`). `credentials_changed(slug)` e `credential_notices()` avvisano
  quando cambiano applicazioni o token.
- **Catalogo** `events::catalog::CATALOG` (9 tipi: sette `call.*` con `ActiveCalls: Elenco`,
  `extension.state` con `Extensions: Elenco`, `presence.changed` con `Presence: Elenco`) ed
  `expand(pattern)` per `*`, `<gruppo>.*` e i nomi esatti.
- **Applicazioni** (`services::applications`): `ApplicationView` con `grants`, `active`;
  `require_writer`, `require_within`, `can_act_on`; scritture sotto `with_admin_lock`;
  `delete_application` cancella applicazione e token; `update_application` e `delete_application`
  chiamano `credentials_changed`. Collezioni `applications` e `app_tokens` in
  `yggdrasil_auth::app_token`, indici nella migrazione 4 di `USER_MIGRATIONS`.
- **v1 delle applicazioni** (`api_v1/applications.rs`): scritture con `V1User` e
  `v1_permission(Module::Applications, …)`; un token non arriva mai lì perché `Applications` non
  si concede alle applicazioni. Utilità `double_option`, `rfc3339`, `tenant_actor` in
  `api_v1/users.rs`.
- **Audit**: `services::audit` (azioni `application.*`, `SYSTEM_ACTOR` = `sistema`) e
  `record_audit`; della piattaforma `services::platform_audit`.
- **Backup**: `backup/catalog.rs` con `TENANT_INCLUDED` e `TENANT_EXCLUDED`; `platform_config`
  del database di controllo è incluso.
- **Pannello**: `pages/applications.rs` (elenco e scheda `/:tenant/admin/applications/:id` con i
  token, dialogo che mostra il token una volta), server function in `ui_applications.rs`, testi in
  `yggdrasil-ui/src/applications.rs`; componenti rust-ui disponibili in `components/ui` (fra gli
  altri `table`, `dialog`, `alert_dialog`, `sheet`, `switch`, `checkbox`, `badge`, `card`,
  `field`, `input`, `select`, `sonner`, `pagination`, `empty`). Sicurezza della piattaforma in
  `pages/security.rs` e `ui_security.rs`.
- **TUI**: `yggdrasil-tui/src/ui/applications.rs`, operazioni `Application*` in `protocol.rs`.
- **Avvio**: `main.rs` avvia `nightly::run` in modalità normale; le catene degli eventi partono
  in `lifecycle::run_with_asterisk`.
- **End-to-end**: container dei telefoni SIPp con `python3` (immagine `packaging/test/sipp/Dockerfile`),
  comandi `run.sh pystart`, `pyout`, `put-file`, `stop`; IP `SIPP_PHONE_IP`, `SIPP_PROVIDER_IP`,
  `SIPP_ALT_IP`; `svc_restart` nel test; la f4a esclude già il prefisso `/api/v1/applications`
  dal confronto esatto dell'OpenAPI.

## 6. Divisione

Nessuna (Ruling 1): 12 rotte v1 e 8 task. Il peso del pezzo non sta nelle rotte ma nel motore
(§10, §11), nel pannello (§20) e nella f4k: tre task indipendenti dopo il primo (§31).

## 7. Regole comuni

Valgono le regole del §6 della spec di 7a e del §7 di 8b, con queste precisazioni:

- **Percorsi** sotto l'applicazione: `/api/v1/applications/{id}/webhooks/…` (il webhook è
  dell'applicazione, come i token). Un `webhook_id` di un'altra applicazione dello stesso tenant
  è 404, come un id inesistente.
- **Ingresso**: letture con `V1Tenant` e `v1_permission(Applications, Lettura)`; scritture con
  `V1User` e `v1_permission(Applications, Scrittura)` (solo la sessione, come le scritture delle
  applicazioni). Rotte della piattaforma con `V1Platform`, scritture con `ctx_for_write`.
- **Regola di scrittura** del pezzo 2 (§6.1, §6.3): `Applications: Scrittura` **propria** (senza
  breakglass) e permessi dell'applicazione entro i propri (`can_act_on`), altrimenti 403
  `forbidden`. Vale anche per prova, rotazione e nuovo tentativo: sono scritture che fanno uscire
  dati dell'applicazione.
- **Corpi** con `deny_unknown_fields`; `PATCH` sui campi presenti, `null` toglie solo i campi
  facoltativi (`description`), `null` su un altro campo 422, `{}` 422; `events` nel `PATCH` si
  sostituisce intero (come `grants` delle applicazioni).
- **Valori del dominio come stringhe** nei corpi e nei filtri (`status`, `type`), letti dal
  handler: un valore sconosciuto è 422 `validation` sul campo con un testo nostro.
- **Date** RFC 3339 in UTC; **id** uuid v4 in stringa (webhook e consegne).
- **Elenchi**: webhook paginati in memoria con `paginate` (al più 5 per applicazione), consegne a
  cursore su MongoDB (§12.6).

## 8. Sottoscrizioni

### 8.1 Campi

| Campo | Regole |
|---|---|
| `id` | uuid v4, generato dal server |
| `application_id` | l'applicazione del percorso |
| `url` | §8.2 |
| `description` | facoltativa, ≤ 200 caratteri; vuota vale assente |
| `events` | 1-20 nomi del WebSocket (tipo esatto, `<gruppo>.*`, `*`), senza doppioni; §8.3 |
| `effective_events` | calcolato: i tipi del catalogo che `events` indica **e** che i permessi attuali dell'applicazione concedono, nell'ordine del catalogo |
| `enabled` | `true` alla creazione; `false` spegne (§8.4) |
| `status` | calcolato: `suspended` se `suspended_at` c'è, altrimenti `disabled` se `enabled` è falso, altrimenti `active` |
| `suspended_at` | istante della sospensione automatica (§10.6), o `null` |
| `consecutive_failures` | consegne fallite di fila (§10.6) |
| `last_success_at`, `last_failure_at` | ultima consegna riuscita e fallita (le prove escluse), o `null` |
| `pending` | consegne `pending` di questo webhook (conteggio) |
| `previous_secret_expires_at` | fine del periodo in cui vale anche il segreto precedente (§8.5), o `null` |
| `created_at`, `updated_at`, `created_by` | come le applicazioni |
| `secret` | **solo** nelle risposte di creazione e rotazione (§8.5) |

Limiti: al più **5** webhook per applicazione e **50** per tenant; oltre, 409 `limit_reached`
**[scelta nostra]**.

### 8.2 URL

Controlli alla scrittura (`POST` e `PATCH`), errore 422 `validation` su `url` con un testo nostro
che dice il motivo:
- URL assoluto leggibile da `reqwest::Url`, ≤ 2048 caratteri, schema `https` o `http`, host
  presente, porta diversa da 0;
- **nessuna credenziale** nell'URL (`utente:password@`): finirebbero dove l'URL si mostra;
- nessun frammento (`#…`);
- host `localhost` o che finisce in `.localhost` rifiutato;
- **host IP letterale**: la classe dell'indirizzo (§11.1) deve essere `public`, oppure `internal`
  dentro una rete aperta per il tenant (§13); `forbidden` sempre rifiutato;
- **`http://`** solo se il tenant ha almeno una rete interna aperta (§13) e, con un IP letterale,
  solo se l'IP è in una di quelle reti: un URL in chiaro verso Internet è rifiutato
  **[scelta nostra]**. Con un nome, la regola vera si applica alla connessione (§11.3).

Un nome non si risolve alla scrittura: la risoluzione cambia nel tempo e il controllo vero è
quello di ogni connessione (§11.3). L'URL non si «normalizza» oltre ciò che fa `Url`; la risorsa
lo restituisce come lo ha salvato.

### 8.3 Tipi di evento e permessi

- Ogni nome di `events` deve indicare almeno un tipo del catalogo (`catalog::expand`):
  altrimenti 422 su `events` («tipo di evento sconosciuto: …»).
- Alla scrittura, ogni nome deve indicare almeno un tipo che i permessi **attuali**
  dell'applicazione concedono: altrimenti 422 su `events` («l'applicazione non ha il permesso
  per …»). `*` e le famiglie valgono come sul WebSocket: «tutti i tipi permessi» **[scelta nostra]**.
- I nomi si salvano come scritti: un tipo che il catalogo aggiungerà in futuro entra da solo in
  `*` e nella sua famiglia, come sul WebSocket.
- Alla consegna (§10.2) vale il permesso del momento: un tipo non più concesso non crea
  consegne, e un tentativo di una consegna già creata che non è più permessa la chiude
  `cancelled` (§10.3). `effective_events` lo mostra.

### 8.4 Spento, sospeso, applicazione sospesa

- `enabled: false`: nessuna consegna nuova; le consegne `pending` diventano `cancelled` con
  l'errore `webhook_disabled`. La prova (§9.5) resta possibile.
- `PATCH` con `enabled: true` riaccende **e** toglie la sospensione (`suspended_at` a `null`,
  `consecutive_failures` a 0), anche se `enabled` era già vero: è il gesto «riattiva» del
  pannello.
- Applicazione sospesa (`active: false`): nessuna consegna nuova per i suoi webhook; i tentativi
  delle consegne `pending` le chiudono `cancelled` con `application_disabled`. Riattivata
  l'applicazione, i webhook ripartono con gli eventi nuovi.
- Applicazione cancellata: `delete_application` cancella anche i suoi webhook e le loro consegne
  (stesso blocco del tenant, prima l'applicazione come oggi).
- Il webhook non usa i token dell'applicazione: funziona anche se l'applicazione non ne ha.

### 8.5 Segreto e rotazione

- Forma **Standard Webhooks**: `whsec_` seguito dal base64 standard di 32 byte casuali
  (generatore crittografico del sistema). La chiave dell'HMAC sono i 32 byte decodificati.
- Generato dal server alla creazione; il client non lo sceglie **[scelta nostra]**.
- Esce solo nella risposta 201 della creazione e nella risposta 200 della rotazione, campo
  `secret`. Il pannello e la TUI lo mostrano una volta, come il valore di un token.
- **Rotazione** `POST …/webhooks/{webhook_id}/secret` con corpo facoltativo
  `{"keep_previous": bool}` (predefinito `true`): segreto nuovo; con `keep_previous` il segreto di
  prima resta valido per **24 ore** (`previous_secret_expires_at`) e ogni consegna di quel periodo
  porta **due** firme (§9.3), così il destinatario cambia segreto senza perdere eventi. Una
  seconda rotazione nel periodo sostituisce il «precedente» con il segreto corrente di quel
  momento (al più un precedente). Con `keep_previous: false` il precedente sparisce subito.
- Un precedente scaduto non firma più: il worker lo ignora dopo `previous_secret_expires_at` e la
  scrittura successiva del webhook (o la rilettura della cache) lo toglie dal documento; la
  risorsa mostra `previous_secret_expires_at: null` appena è passato.

## 9. Consegna

### 9.1 Richiesta

`POST` all'URL del webhook, corpo JSON (`Content-Type: application/json`) = **la busta del
pezzo 3** (`{id, type, at, tenant, data}`), la stessa stringa già serializzata dal bus
(`PublishedEvent::full` o `::masked`, §10.2), senza altre trasformazioni.

### 9.2 Intestazioni

| Intestazione | Valore |
|---|---|
| `webhook-id` | `id` della consegna (uuid): lo stesso in ogni tentativo della stessa consegna, chiave di deduplicazione del destinatario |
| `webhook-timestamp` | secondi Unix dell'**invio di questo tentativo** |
| `webhook-signature` | `v1,<firma>`; due voci separate da uno spazio nel periodo della rotazione (§8.5) |
| `content-type` | `application/json` |
| `user-agent` | `Yggdrasil-Webhooks/<versione del pacchetto>` |
| `yggdrasil-event` | il `type` della busta |
| `yggdrasil-attempt` | numero del tentativo, da 1 |

Nessun'altra intestazione, nessun cookie, nessuna credenziale.

### 9.3 Firma

Come la specifica Standard Webhooks **[scelta nostra]**: `firma = base64(HMAC-SHA256(chiave,
"<webhook-id>.<webhook-timestamp>.<corpo>"))`, base64 standard con il riempimento. La firma si
ricalcola a ogni tentativo (la marca temporale cambia). Nel periodo della rotazione la prima voce
è quella del segreto nuovo. Il README documenta la verifica (finestra consigliata di ±5 minuti
sulla marca temporale, confronto a tempo costante, deduplicazione su `webhook-id`) con un esempio
in Python con la sola libreria standard e il rimando alle librerie Standard Webhooks.

### 9.4 Esito

- **Riuscita**: risposta con stato 2xx entro il tempo massimo (§11.4). Il corpo della risposta si
  legge al più per 4 KiB e si scarta (nessun salvataggio).
- **Fallimento da ritentare**: qualunque altro stato (3xx compresi: i redirect non si seguono),
  tempo scaduto, errore di connessione, di DNS o di TLS.
- **Fallimento definitivo** (nessun altro tentativo): indirizzo vietato (`blocked_address`) o URL
  in chiaro verso un indirizzo non aperto (`insecure_url`), §11.3: è configurazione, non un guasto
  passeggero.
- Codici d'errore del tentativo (campo `error`, inglese, mai il testo della libreria): `timeout`,
  `connect`, `dns`, `tls`, `redirect` (3xx), `http_status` (con `status_code`),
  `blocked_address`, `insecure_url`, `internal`.

### 9.5 Prova (`webhook.ping`)

`POST …/webhooks/{webhook_id}/ping` manda subito, **in modo sincrono**, un evento di prova e
risponde 200 con la consegna (§12.7) dopo il tentativo, riuscito o no. Busta:
`{"id": "<id della consegna>", "type": "webhook.ping", "at": <adesso>, "tenant": <slug>,
"data": {"webhook_id": …, "application_id": …}}`. Un tentativo solo, nessun nuovo tentativo
automatico; la prova compare nel registro (`kind: "ping"`), non conta per la sospensione né per
`last_success_at`/`last_failure_at`, ed è possibile anche con il webhook spento o sospeso (serve a
verificare prima di riaccendere). La prova passa dallo stesso client, dalla stessa politica di
rete (§11) e dalla stessa firma delle consegne. Una prova alla volta per webhook: una seconda mentre la prima è
in corso è 409 `conflict` **[scelta nostra]**. `webhook.ping` non è nel catalogo e non si
sottoscrive; il suo schema (`WebhookPingData`) è nell'OpenAPI.

## 10. Motore delle consegne

### 10.1 Semantica

**Almeno una volta, senza ordine garantito** **[scelta nostra]**: ogni evento sottoscritto crea
una consegna per webhook, salvata in MongoDB prima del primo tentativo; un tentativo interrotto da
un arresto si rifà dopo il riavvio (stesso `webhook-id`). Le consegne di uno stesso webhook
viaggiano in parallelo (al più 4 per webhook), quindi un nuovo tentativo di un evento vecchio può
arrivare dopo un evento nuovo. Il destinatario ordina con `at` e con il numero dopo il trattino
dell'`id` della busta (crescente nel processo) e deduplica su `webhook-id`. Scritto nel README.

### 10.2 Smistamento

Un task `webhooks::dispatch` legge il bus (`EventBus::subscribe`) e, per ogni evento:
1. prende dalla cache dei webhook (§10.7) quelli del tenant dell'evento, accesi, non sospesi, con
   l'applicazione attiva, il cui `effective_events` contiene il tipo;
2. per ciascuno sceglie la vista: `full` se l'applicazione ha `PersonalData: Lettura`, altrimenti
   `masked` (stessa regola e stessi livelli del WebSocket);
3. se il webhook ha già **1000** consegne `pending`, scrive la consegna con stato `dropped` e
   nessun tentativo (resta nel registro e si può ritentare a mano), con un `warn!` senza dati;
   altrimenti la scrive `pending` con `next_attempt_at` = adesso e la mette nella coda in memoria.

Le consegne di uno stesso evento si scrivono con un solo `insert_many`. Se il ricevitore del bus resta
indietro (`Lagged`), gli eventi persi non producono consegne: `warn!` con il numero, nessun altro
effetto (il bus non aspetta mai i webhook) **[scelta nostra]**.

### 10.3 Tentativi

Un task `webhooks::worker` tiene una coda in memoria ordinata per `next_attempt_at` (tenant, id
della consegna) e prova le consegne scadute rispettando **32** tentativi contemporanei in tutto
il processo e **4** per webhook. Prima di ogni tentativo rilegge dalla cache webhook e
applicazione e chiude la consegna senza inviarla se:
- il webhook non c'è più → `cancelled`, `webhook_missing`;
- è spento o sospeso → `cancelled`, `webhook_disabled` / `webhook_suspended`;
- l'applicazione è sospesa o non c'è più → `cancelled`, `application_disabled`;
- il tipo non è più permesso, o la consegna è `full` e l'applicazione non ha più
  `PersonalData: Lettura` → `cancelled`, `forbidden` (mai un corpo con i numeri a chi non può più
  vederli; il corpo non si «rimaschera») **[scelta nostra]**;
- il tenant non è attivo (per esempio durante il ripristino di un backup) → nessun invio, nuovo
  controllo dopo 60 secondi, il tentativo non conta.

Dopo il tentativo: un elemento in `attempts` (`at`, `duration_ms`, `status_code` o `null`,
`error` o `null`), al più 20 elementi per consegna (i più vecchi escono); riuscita → `delivered`,
`completed_at`; fallimento definitivo o tentativi finiti → `failed`, `completed_at`; altrimenti
`next_attempt_at` secondo il §10.4.

### 10.4 Attese

Attesa dopo il tentativo *n* (`WebhookTimings::schedule`, predefinita) **[scelta nostra]**:

| Dopo il tentativo | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
|---|---|---|---|---|---|---|---|
| Attesa | 10 s | 1 min | 5 min | 30 min | 2 h | 6 h | 12 h |

Otto tentativi in tutto, l'ultimo circa 20 h 46 min dopo il primo. Ogni attesa ha uno scarto
casuale di ±10%. Con una risposta 429 o 503 che porta `Retry-After` (secondi interi) l'attesa è il
massimo fra quella della tabella e `Retry-After`, con un tetto di 1 ora. Un nuovo tentativo a
mano (§12.8) riparte dal primo gradino.

### 10.5 Riavvio e arresto

- All'avvio, dopo le migrazioni, il worker legge le consegne `pending` di ogni tenant attivo e le
  rimette in coda con il loro `next_attempt_at` (quelle scadute partono subito, nei limiti di
  concorrenza).
- All'arresto i task si fermano; i tentativi in volo si interrompono e restano `pending` (saranno
  rifatti: almeno una volta).
- I task partono in `main.rs` accanto a `nightly::run`, solo in modalità normale e anche senza
  Asterisk (la coda di prima di un riavvio va svuotata comunque).

### 10.6 Sospensione

- `consecutive_failures` conta le consegne (non i tentativi, non le prove) chiuse `failed`; una
  consegna `delivered` lo azzera. `dropped` e `cancelled` non contano.
- A **10** consegne fallite di fila il webhook si sospende **[scelta nostra]**: `suspended_at`
  = adesso, le consegne `pending` diventano `cancelled` con `webhook_suspended`, audit
  `webhook.suspend` con attore `sistema`, `warn!` con id del webhook e origine (§17). Con le attese
  del §10.4 un destinatario morto con traffico continuo viene sospeso dopo circa 21 ore.
- Si riattiva solo con `PATCH {"enabled": true}` (§8.4). Le consegne cancellate si possono
  ritentare a mano dopo la riattivazione.

### 10.7 Cache dei webhook

`WebhookRegistry` in memoria, per tenant: webhook (con segreti) e, per ogni applicazione che ne
ha, `active` e `grants`. Si rilegge per un tenant: all'avvio, dopo ogni scrittura del servizio
dei webhook su quel tenant (`invalidate(slug)`), a ogni `EventBus::credentials_changed(slug)`
(che le applicazioni già mandano), e ogni **60 secondi** per tutti i tenant attivi (copre un
ripristino di backup e i cambi senza avviso). I contatori (`consecutive_failures`, `last_*`)
stanno in MongoDB e il worker li aggiorna con `$inc`/`$set` atomici.

### 10.8 Registro e conservazione

- Collezione `webhook_deliveries` nel database del tenant, una voce per consegna (§18).
- Indice TTL su `created_at`: **7 giorni** **[scelta nostra]** (copre un fine settimana di guasto
  più le 21 ore dei tentativi); le consegne di un webhook cancellato si cancellano con lui.
- Il corpo si salva perché serve ai tentativi dopo un riavvio e ai nuovi tentativi a mano; per
  questo la collezione è fuori dal backup (dati di esercizio con numeri, come `cdr`).

### 10.9 Tempi dei test

`WebhookTimings` (attese, tempo di connessione, tempo massimo, intervallo della rilettura,
soglia di sospensione, durata del segreto precedente) sta nello stato condiviso dei webhook con
un `set_timings` per i test, come `ProtocolTimings` del bus. In produzione i valori sono quelli di
questa spec e non si configurano.

## 11. Rete in uscita e SSRF

### 11.1 Classi degli indirizzi

Funzione pura `webhooks::net::classify(IpAddr) -> AddressClass` con tre classi
**[scelta nostra]** (`Ipv4Addr::is_global` non è stabile: la tabella è nostra, con un test per
riga):

| Classe | IPv4 | IPv6 |
|---|---|---|
| `forbidden` (mai) | `0.0.0.0/8`, `127.0.0.0/8`, `169.254.0.0/16`, `224.0.0.0/4`, `255.255.255.255/32` | `::/128`, `::1/128`, `fe80::/10`, `ff00::/8`, `2001::/32` (Teredo) |
| `internal` (solo se aperta per il tenant) | `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `100.64.0.0/10`, `192.0.0.0/24`, `192.0.2.0/24`, `198.18.0.0/15`, `198.51.100.0/24`, `203.0.113.0/24`, `240.0.0.0/4` | `fc00::/7`, `fec0::/10`, `2001:db8::/32`, `100::/64` |
| `public` | il resto | il resto |

Gli IPv6 che contengono un IPv4 (`::ffff:0:0/96` mappati, `64:ff9b::/96` NAT64, `2002::/16`
6to4) prendono la classe dell'IPv4 contenuto.

### 11.2 Reti aperte

Un indirizzo `internal` è ammesso solo se sta in una rete che la piattaforma ha aperto per quel
tenant (§13). Un `forbidden` non si apre mai: nemmeno la piattaforma può far chiamare al
centralino sé stesso, MongoDB, ARI o i metadati del cloud.

### 11.3 Controllo a ogni connessione

- **Risolutore nostro** (`reqwest::dns::Resolve`): risolve il nome con il risolutore del sistema
  (`tokio::net::lookup_host`, quindi anche `/etc/hosts`) e classifica **ogni** indirizzo
  ottenuto; se anche uno solo non è ammesso per il tenant, la connessione fallisce con
  `blocked_address` (nessun filtro silenzioso: una risposta mista è sospetta) **[scelta nostra]**.
  La connessione usa gli indirizzi controllati: nessun *DNS rebinding* fra controllo e
  connessione.
- **IP letterali**: `reqwest` non passa dal risolutore per un host IP; il worker classifica l'IP
  prima della richiesta, con la stessa regola.
- **`http://`**: ammesso solo se tutti gli indirizzi sono `internal` in reti aperte per il tenant;
  altrimenti `insecure_url` (un nome che risolve su Internet non riceve eventi in chiaro).
- **Un client per tenant**, perché le reti aperte dipendono dal tenant: il risolutore porta lo
  slug e legge le reti aperte del momento a ogni risoluzione (un cambio delle reti vale dalla
  connessione successiva). Le connessioni restano nel pool del client (si riusano solo verso lo
  stesso host, già controllato); il pool tiene al più 2 connessioni ferme per host per 30 secondi.
- **Nessun redirect** (`redirect::Policy::none()`), **nessun proxy** (`no_proxy()`: un
  `HTTPS_PROXY` dell'ambiente farebbe uscire le richieste senza i nostri controlli) **[scelta
  nostra]**.
- **TLS**: verifica dei certificati con l'archivio del sistema (lo stesso verificatore della
  piattaforma che `reqwest` 0.13 usa nell'aggiornamento); nessuna opzione per spegnerla.

### 11.4 Tempi e dimensioni

Connessione al più **5 s**, richiesta intera (compresa la lettura dello stato e dei primi 4 KiB
del corpo) al più **10 s** **[scelta nostra]**. Una busta degli eventi è di pochi KiB; nessun
limite in più sulla richiesta.

### 11.5 Test

Il controllo è una politica iniettabile (`DestinationPolicy`) nello stato condiviso: in
produzione quella di questo capitolo; con la feature `test-fixtures` i test possono ammettere il
loopback e aggiungere una radice TLS di prova, per parlare con un destinatario axum locale. Il
Task 1 verifica che `test-fixtures` non entri nel binario di rilascio; il Task 2 trova la
chiamata di `ClientBuilder` 0.13 che aggiunge una radice di prova accanto al verificatore della
piattaforma (se non convivono, il client dei test usa solo la radice di prova; il client di
produzione non cambia).

## 12. Rotte v1 del tenant

### 12.1 Elenco

| Metodo e percorso | Ingresso e permesso | Cosa |
|---|---|---|
| `GET /api/v1/applications/{id}/webhooks` | `V1Tenant`, Applications: Lettura | elenco dei webhook |
| `POST /api/v1/applications/{id}/webhooks` | `V1User`, Applications: Scrittura | crea (§12.2) |
| `GET /api/v1/applications/{id}/webhooks/{webhook_id}` | `V1Tenant`, Applications: Lettura | dettaglio |
| `PATCH /api/v1/applications/{id}/webhooks/{webhook_id}` | `V1User`, Applications: Scrittura | modifica (§12.3) |
| `DELETE /api/v1/applications/{id}/webhooks/{webhook_id}` | `V1User`, Applications: Scrittura | cancella con le consegne, 204 |
| `POST /api/v1/applications/{id}/webhooks/{webhook_id}/secret` | `V1User`, Applications: Scrittura | rotazione (§8.5) |
| `POST /api/v1/applications/{id}/webhooks/{webhook_id}/ping` | `V1User`, Applications: Scrittura | prova (§9.5) |
| `GET /api/v1/applications/{id}/webhooks/{webhook_id}/deliveries` | `V1Tenant`, Applications: Lettura | registro (§12.6) |
| `GET /api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}` | `V1Tenant`, Applications: Lettura | dettaglio (§12.7) |
| `POST /api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}/retry` | `V1User`, Applications: Scrittura | nuovo tentativo (§12.8) |

Le letture con `V1Tenant`: in pratica solo la sessione, perché `Applications` non si concede a
un'applicazione (la guardia dà 403 a un Bearer), come le letture delle applicazioni.

### 12.2 Creazione

`POST` con `{url, description?, events, enabled?}` → 201 con la risorsa (§8.1) **più** `secret`,
intestazione `Location`. Validazione completa prima della scrittura (§8.2, §8.3), limiti (§8.1),
tutto sotto `with_admin_lock` (come i token). Audit `webhook.create`.

### 12.3 Modifica

`PATCH` con `url`, `description`, `events`, `enabled` (almeno uno). Cambiare `url` non tocca le
consegne `pending`: i tentativi successivi vanno al nuovo URL. `enabled` come nel §8.4. 200 con la
risorsa riletta. Audit `webhook.update` (campi cambiati, non i valori, salvo le origini, §16) e
`webhook.enable`/`webhook.disable` quando cambia `enabled` o si toglie una sospensione.

### 12.4 Cancellazione

204; cancella webhook e consegne (anche `pending`: i tentativi in coda trovano `webhook_missing`
e si scartano). Audit `webhook.delete`.

### 12.5 Rotazione e prova

Rotazione: 200 con la risorsa e `secret`; audit `webhook.secret_rotate` (con `keep_previous`).
Prova: 200 con la consegna dopo il tentativo; audit `webhook.ping`.

### 12.6 Registro

`GET …/deliveries`: dal più recente, a cursore su (`created_at`, `id`) in MongoDB, `limit` 1-200
(predefinito 50). Filtri `status` (`pending`, `delivered`, `failed`, `dropped`, `cancelled`) e
`type` (un tipo del catalogo o `webhook.ping`; altro 422 sul campo). Ogni voce:
`{id, webhook_id, kind, type, event_id, status, view, created_at, next_attempt_at, completed_at,
attempts_count, last_attempt}` con `kind` = `event` o `ping`, `event_id` l'`id` della busta
(`null` per la prova), `view` = `full` o `masked`, `last_attempt` = `{at, duration_ms,
status_code, error}` o `null`.

### 12.7 Dettaglio della consegna

La voce del registro più `attempts` (tutti, al più 20), `error` della chiusura
(`webhook_disabled`, `forbidden`, …, o `null`) e `payload`: la busta come oggetto JSON, **solo** se
la consegna è `masked` o se chi legge ha `PersonalData: Lettura` (livello effettivo, come le
letture della v1); altrimenti `payload: null` e `payload_hidden: true` **[scelta nostra]**. Mai le
intestazioni né la firma, mai la risposta del destinatario.

### 12.8 Nuovo tentativo

`POST …/retry` → 202 con la consegna `pending` (attese dal primo gradino, `attempts` conservati).
Solo per `failed`, `dropped`, `cancelled`: altrimenti 409 `conflict`. Se il webhook ha già 1000
consegne `pending` (§10.2): 409 `limit_reached`. Il webhook deve essere
acceso e non sospeso e l'applicazione attiva: altrimenti 409 `conflict` con il motivo. Vale anche
per una prova (si ritenta come una consegna normale). Il permesso del tipo e della vista si
ricontrolla al tentativo (§10.3). Audit `webhook.delivery_retry`.

## 13. Rotte v1 della piattaforma: reti interne dei webhook

| Metodo e percorso | Ingresso | Cosa |
|---|---|---|
| `GET /api/v1/platform/webhook-networks` | `V1Platform` | `{"networks": [{"network": "192.168.10.0/24", "tenants": ["acme"]}, …]}` |
| `PUT /api/v1/platform/webhook-networks` | `V1Platform`, `ClientAddr` | sostituisce l'elenco intero; 200 con l'elenco riletto |

- Corpo `{"networks": [...]}` con `deny_unknown_fields`, `networks` obbligatorio; un elenco
  vuoto chiude tutte le reti interne.
- Lista intera con `PUT`, come le sotto-risorse a lista di 7a (§6.2): è una politica piccola
  (al più **50** voci) che si legge e si scrive tutta insieme **[scelta nostra]**.
- `network`: CIDR letto con lo stesso tipo delle reti della sicurezza (`Cidr`, stessa regola sui
  bit dell'host); deve stare **tutto** nella classe `internal` (§11.1): una rete che tocca
  `forbidden` o `public` è 422 su `networks` con la rete nel messaggio («una rete pubblica è già
  raggiungibile» / «questa rete non si apre mai»). Doppioni 422.
- `tenants`: `null` = tutti i tenant; altrimenti un elenco non vuoto di slug esistenti (slug
  sconosciuto 422 su `networks`).
- Salvata nel documento `_id: "webhooks"` di `platform_config` (nel backup del database di
  controllo). Vale dalla connessione successiva (§11.3); i tentativi verso una rete tolta falliscono
  con `blocked_address`.
- Audit della piattaforma `webhooks.networks.set` con le reti e i tenant.
- Predefinito: elenco vuoto (solo indirizzi pubblici, solo HTTPS).

## 14. Errori

La tabella del §16 di 7a e del §17 di 8b vale com'è, con in più:

| Caso | Stato e codice |
|---|---|
| Applicazione o webhook o consegna inesistenti, o di un'altra applicazione | 404 `not_found` |
| Scrittura senza `Applications: Scrittura` propria, o su un'applicazione più forte di chi scrive | 403 `forbidden` |
| Bearer su una rotta dei webhook | 403 `forbidden` (guardia: `Applications` non si concede) |
| URL non valido, vietato, in chiaro non ammesso | 422 `validation` su `url` |
| Tipo sconosciuto o non permesso all'applicazione | 422 `validation` su `events` |
| Più di 5 webhook per applicazione o 50 per tenant | 409 `limit_reached` |
| Prova già in corso | 409 `conflict` |
| Nuovo tentativo con 1000 consegne già `pending` | 409 `limit_reached` |
| Nuovo tentativo di una consegna `pending` o `delivered`, o con webhook spento, sospeso o applicazione sospesa | 409 `conflict` |
| Filtro `status` o `type` sconosciuto | 422 `validation` sul campo |
| Rete dei webhook non valida, pubblica, vietata, doppia, tenant sconosciuto, oltre 50 | 422 `validation` su `networks` |

Gli esiti dei tentativi non sono errori della v1: stanno nella consegna (`status`, `error`,
`status_code`). Un errore di MongoDB è `internal` con il testo fisso di oggi; il dettaglio va nel
log.

## 15. Permessi

Nessun modulo nuovo **[scelta nostra]**: i webhook sono parte dell'applicazione e si gestiscono
come i suoi token (pezzo 2, §6). `PermissionDeclaration` per le 10 rotte del tenant (modulo
`Applications`, `Lettura` per i `GET`, `Scrittura` per il resto, operazioni
`api_v1.webhooks.<azione>`), `PlatformRoute` per le 2 della piattaforma. Il corpo delle consegne
segue in più `PersonalData: Lettura` (§12.7). Gli eventi che il webhook riceve seguono i permessi
dell'applicazione (§8.3), non quelli di chi l'ha configurato.

## 16. Audit

Azioni nuove del tenant (`services::audit`): `webhook.create`, `webhook.update`,
`webhook.enable`, `webhook.disable`, `webhook.delete`, `webhook.secret_rotate`, `webhook.ping`,
`webhook.delivery_retry`, `webhook.suspend` (attore `sistema`). Soggetto:
`<nome dell'applicazione>: <id del webhook> (<origine>)`, dove **origine** = schema, host e porta
dell'URL, **mai** percorso né query; per `webhook.update` anche i nomi dei campi cambiati e, se
cambia l'URL, `origine prima → origine dopo`; per `webhook.delivery_retry` anche l'id della
consegna. Azione nuova della piattaforma: `webhooks.networks.set` (reti e tenant). Mai il segreto,
mai l'URL intero, mai un corpo. Nessuna voce per le letture né per le consegne automatiche.

## 17. Segreti e dati

- Il segreto sta **in chiaro** nel documento del webhook (serve a firmare), come la password SMTP
  e le password SIP di oggi; protetto come loro dal backup cifrato con `age` **[scelta nostra]**
  (il portafoglio delle credenziali è della Fase 6).
- `Debug` scritto a mano per il documento del webhook, la risorsa creata e ogni struttura che
  porta un segreto (`***`, come `SmtpInput`); nessun `#[derive(Debug)]` su di esse.
- Log del modulo dei webhook: id del webhook, della consegna e della busta, slug, origine (§16),
  codici d'errore e stati HTTP; mai URL intero, segreto, firma, corpo, numeri o nomi. L'errore
  della libreria va nel log a livello `debug` e solo dopo averlo ripulito dall'URL (la classe
  `reqwest::Error` porta l'URL: si usa `without_url()`).
- Il registro delle consegne contiene il corpo (con i numeri se `full`): fuori dal backup, TTL di
  7 giorni, mostrato solo secondo il §12.7.

## 18. Modello dati, migrazioni, backup

- **Modulo nuovo** `yggdrasil_auth::webhook` (accanto ad `app_token`) con le costanti
  `WEBHOOKS_COLLECTION` = `webhooks` e `WEBHOOK_DELIVERIES_COLLECTION` = `webhook_deliveries` e
  i nomi degli indici.
- **`webhooks`**: `_id` (uuid), `app_id`, `url`, `description`, `events`, `enabled`, `secret`,
  `previous_secret`, `previous_secret_expires_at`, `suspended_at`, `consecutive_failures`,
  `last_success_at`, `last_failure_at`, `created_at`, `created_by`, `updated_at`.
- **`webhook_deliveries`**: `_id` (uuid), `webhook_id`, `app_id`, `kind`, `event_id`, `type`,
  `view`, `body` (stringa), `status`, `error`, `attempts` (al più 20), `schedule_step`,
  `next_attempt_at`, `created_at`, `completed_at`.
- **`USER_MIGRATIONS` versione 5**: indice `app_id_1` su `webhooks`; su `webhook_deliveries`
  `{webhook_id: 1, created_at: -1, _id: -1}` (registro), `status_1_next_attempt_at_1` (ripresa all'avvio),
  TTL `created_at_1` con `expireAfterSeconds` 604800; `down` toglie gli indici.
- **Backup**: `webhooks` in `TENANT_INCLUDED` (con i segreti: un ripristino rimette in funzione i
  webhook con il segreto che il destinatario conosce, come i token col loro hash);
  `webhook_deliveries` in `TENANT_EXCLUDED`. Test accanto a `applications_and_tokens_are_backed_up`.
- Reti dei webhook: `platform_config` `_id: "webhooks"` (già incluso).

## 19. Componenti del server

- `crates/yggdrasil-server/src/webhooks/`:
  - `net.rs`: `classify`, `AddressClass`, `DestinationPolicy`, il risolutore e la costruzione dei
    client per tenant (§11), puro dove può;
  - `sign.rs`: segreto, firma Standard Webhooks, intestazioni (§9.2-§9.3), puro;
  - `policy.rs`: attese, scarto, `Retry-After`, esito di un tentativo, sospensione, puro con
    l'orologio iniettato (§10.3-§10.6);
  - `registry.rs`: `WebhookRegistry` (§10.7);
  - `dispatch.rs`, `worker.rs`: i due task (§10.2, §10.3, §10.5);
  - `store.rs`: letture e scritture di `webhook_deliveries` e dei contatori;
  - `mod.rs`: `WebhooksShared` (`Clone + Default`: cache, coda, timings, politica, prove in
    corso) dentro `ServicesShared` (`state.services.webhooks()`), come il bus: nessun campo nuovo
    in `AppState` **[scelta nostra]**.
- `services::webhooks`: regole del §7-§8 e del §12 (crea, modifica, cancella, rotazione, prova,
  registro, dettaglio, nuovo tentativo, reti della piattaforma), usato da v1, pannello e TUI.
- `services::applications::delete_application` cancella anche webhook e consegne; dopo ogni
  scrittura che già chiama `credentials_changed` non serve altro (la cache ascolta gli avvisi).
- Dipendenze: `reqwest` passa fra le `[dependencies]` di `yggdrasil-server` (stessa versione del
  workspace, nessun crate nuovo nel `Cargo.lock`), `hmac = "0.12.1"` nel workspace (già nel
  `Cargo.lock`), con il commento `cargo info` come le altre.
- `api_v1/webhooks.rs` (tenant) e `api_v1/platform_webhooks.rs` (piattaforma), ciascuno con
  `ROUTES` e `Doc`, aggiunti ad `all_routes()` e `openapi()` dal Task 1 (moduli vuoti).

## 20. Pannello (solo componenti e blocchi rust-ui)

Il pannello cambia: tre punti, tutti con server function sui servizi (decisione 3 della
scomposizione), testi in `yggdrasil-ui/src/webhooks.rs`, nessun controllo nativo né shell a mano.

1. **Scheda dell'applicazione** (`/:tenant/admin/applications/:id`): sezione «Webhook» dopo i
   token, in una `Card`: `Table` con URL (origine e percorso accorciato, mai la query), eventi
   (numero e `Badge` dei gruppi), stato (`Badge`: «Attivo», «Spento», «Sospeso»), ultima consegna
   (data ed esito), link «Dettaglio». Pulsante «Nuovo webhook» (`Button`) che apre un `Dialog`:
   `Field` + `Input` per URL e descrizione, una `Checkbox` per ogni tipo del catalogo (i tipi non
   permessi all'applicazione disabilitati con la spiegazione in `FieldDescription`) e una
   `Checkbox` «Tutti gli eventi permessi» (`*`). Dopo la creazione, lo stesso dialogo del valore
   di un token mostra il segreto una volta, con copia e avviso. Stato vuoto con `Empty`. Azioni
   solo per chi può (`can_act_on`), come i token.
2. **Pagina del webhook** (`/:tenant/admin/applications/:id/webhooks/:webhook_id`, rotta nuova
   in `app.rs`): `PageHeader` con «Prova» (risultato in un `sonner`) e «Elimina» (`AlertDialog`);
   `Card` delle impostazioni (URL, descrizione, tipi come sopra, `Switch` «Acceso»; se sospeso un
   `Alert` con «Riattiva»); `Card` «Segreto» con «Ruota il segreto» (`AlertDialog` con una
   `Checkbox` «Mantieni il segreto precedente per 24 ore», poi il dialogo del segreto); `Card`
   «Consegne» con `Table` (data, evento, stato in `Badge`, tentativi, ultimo esito), filtro
   dello stato con `Select`, «Carica altre» a cursore come l'elenco delle applicazioni; una riga
   apre uno `Sheet` con i tentativi (`Table`), il corpo se visibile (lo stesso blocco di testo
   preformattato già usato dalle anteprime del pannello) o l'avviso «corpo nascosto: serve Dati
   personali», e «Ritenta» quando ammesso.
3. **Sicurezza della piattaforma** (`pages/security.rs`): `Card` «Reti interne raggiungibili
   dai webhook» con `Table` (rete, tenant o «Tutti»), «Aggiungi» in un `Dialog` (`Input` del CIDR,
   `Checkbox` per tenant e «Tutti i tenant»), «Togli» con `AlertDialog`; il salvataggio manda
   l'elenco intero (stesso servizio del `PUT`).

Server function nuove in `ui_webhooks.rs` (tenant) e in `ui_security.rs` (piattaforma), dichiarate
come le altre (il test `ui_routes_declared` le conta).

## 21. TUI

Stesse funzioni e stesse regole del pannello: nella schermata «Applicazioni», scheda
dell'applicazione con l'elenco dei webhook; schermata del webhook con impostazioni, accensione,
rotazione (segreto mostrato una volta), prova, cancellazione e registro delle consegne con
dettaglio e «Ritenta»; nella sicurezza della piattaforma l'elenco delle reti dei webhook.
Operazioni nuove in `protocol.rs`: `WebhooksList`, `WebhookGet`, `WebhookCreate`,
`WebhookUpdate`, `WebhookDelete`, `WebhookRotateSecret`, `WebhookPing`, `WebhookDeliveries`,
`WebhookDelivery`, `WebhookDeliveryRetry`, `PlatformWebhookNetworksGet`,
`PlatformWebhookNetworksSet` (aggiornare il conteggio di
`op_name_is_the_wire_tag_for_every_variant`). Il segreto esce solo nelle risposte di
`WebhookCreate` e `WebhookRotateSecret`.

## 22. OpenAPI e inventario

- Tag `webhooks` con la descrizione del protocollo (intestazioni, firma, attese, sospensione,
  almeno una volta, deduplicazione); rotte della piattaforma nel tag `platform`.
- Schemi: `WebhookBody`, `WebhookCreated` (con `secret`), `NewWebhookBody`, `WebhookPatchBody`,
  `RotateSecretBody`, `DeliveryBody`, `DeliveryDetailBody`, `AttemptBody`, `WebhookNetworksBody`,
  `WebhookNetworkBody`, `WebhookPingData`; la busta (`EventEnvelope`) è già nei componenti.
  Nessuna sezione `webhooks` di OpenAPI 3.1: il contratto della richiesta in uscita sta nella
  descrizione del tag e nel README **[scelta nostra]**.
- Risposte documentate: 200, 201, 202, 204, 400, 401, 403, 404, 409, 422 e 500 dove accadono;
  `security` `session` (e `bearer` sulle letture, che rispondono 403 a un token, come le
  applicazioni), `platform_session` sulla piattaforma.
- `QUERY_FIELDS` impara `status` e `type` se non li ha.
- Gli inventari esistenti (`every_v1_route_is_documented_and_vice_versa`,
  `every_v1_route_declares_permission`, `platform_routes_are_declared_exactly`) coprono le rotte
  nuove senza modifiche alla loro logica.

## 23. Rotte v1: elenco esatto

| # | Metodo | Percorso | Ingresso | Audit |
|---|---|---|---|---|
| 1 | GET | `/api/v1/applications/{id}/webhooks` | Applications: Lettura | — |
| 2 | POST | `/api/v1/applications/{id}/webhooks` | sessione, Applications: Scrittura | `webhook.create` |
| 3 | GET | `/api/v1/applications/{id}/webhooks/{webhook_id}` | Applications: Lettura | — |
| 4 | PATCH | `/api/v1/applications/{id}/webhooks/{webhook_id}` | sessione, Applications: Scrittura | `webhook.update` / `webhook.enable` / `webhook.disable` |
| 5 | DELETE | `/api/v1/applications/{id}/webhooks/{webhook_id}` | sessione, Applications: Scrittura | `webhook.delete` |
| 6 | POST | `/api/v1/applications/{id}/webhooks/{webhook_id}/secret` | sessione, Applications: Scrittura | `webhook.secret_rotate` |
| 7 | POST | `/api/v1/applications/{id}/webhooks/{webhook_id}/ping` | sessione, Applications: Scrittura | `webhook.ping` |
| 8 | GET | `/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries` | Applications: Lettura | — |
| 9 | GET | `/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}` | Applications: Lettura (+ PersonalData per il corpo) | — |
| 10 | POST | `/api/v1/applications/{id}/webhooks/{webhook_id}/deliveries/{delivery_id}/retry` | sessione, Applications: Scrittura | `webhook.delivery_retry` |
| 11 | GET | `/api/v1/platform/webhook-networks` | piattaforma | — |
| 12 | PUT | `/api/v1/platform/webhook-networks` | piattaforma, `ClientAddr` | `webhooks.networks.set` |

## 24. Test Rust

Nessun test da convertire (nessuna rotta vecchia). Nuovi:
- **unitari** in `webhooks/`: una riga per ogni rete della tabella del §11.1 (e i tre casi di
  IPv4 contenuto), regole dell'URL (§8.2), firma col vettore di prova pubblicato dalla specifica
  Standard Webhooks (copiato nel test con il link) e con due segreti, attese e scarto con
  `Retry-After`, conteggio della sospensione, `Debug` senza segreto;
- **`webhooks_delivery.rs`** (MongoDB del pool, destinatario axum locale con la politica dei test):
  consegna e firma verificata dal destinatario; tentativi con attese accorciate e un destinatario
  che risponde 503 poi 200; `Retry-After`; tempo scaduto; redirect non seguito; sospensione dopo
  10 fallite con le consegne `pending` cancellate e l'audit di `sistema`; ripresa dopo un
  «riavvio» (nuovo worker sullo stesso database); coda piena → `dropped`; cambio dei permessi
  fra creazione e tentativo → `cancelled` `forbidden`; applicazione sospesa; risolutore che
  restituisce un indirizzo vietato (risolutore finto) → `blocked_address` senza connessione;
  `http://` verso un indirizzo non aperto → `insecure_url`; HTTPS con la radice di prova e senza
  (`tls`);
- **`api_v1_webhooks.rs`**: 200/401/403 per ogni rotta (Bearer 403, utente senza `Applications`
  403, applicazione più forte 403), validazioni (§14), `secret` solo in 201 e nella rotazione,
  limiti, `PATCH` (`{}`, `null`, campo sconosciuto), registro a cursore e filtri, corpo nascosto
  senza `PersonalData`, nuovo tentativo e i suoi 409, prova sincrona, reti della piattaforma
  (401 col tenant, 403 senza `ClientAddr`, 422), cancellazione a cascata con l'applicazione;
- **backup**: classificazione di `webhooks` e `webhook_deliveries`;
- **pannello e TUI**: test delle funzioni di conversione come quelli di `ui_applications.rs` e
  del protocollo.

Regole: quelle del §22 della spec di 7a; test con `packaging/dev/test.sh` e filtro.

## 25. Prova end-to-end: sezione f4k

Su debian-12 e alpine-3.22, dopo la `f4j` e prima della 17, con `[f4k]=16c` in `e2e_select`.
Destinatario: `packaging/test/sipp/whreceiver.py` (python3, libreria standard: `http.server`,
`ssl`, `hmac`), avviato nel container «alt» (`SIPP_ALT_IP`) con `run.sh pystart`: ascolta in
HTTP e in HTTPS (certificato per `f4k-ricevitore.test` firmato da una CA di prova generata dalla
sezione), scrive ogni richiesta in JSONL (intestazioni, corpo, esito della verifica della firma)
e risponde secondo un file di comando (`put-file`): `ok`, `fail <n> <stato>` (le prossime *n*
richieste con quello stato), `fail-all <stato>`. Il segreto arriva al destinatario con
`put-file` e non compare mai sulla riga di comando né nell'output. Porte, interni e numeri liberi
(proposta: 18100 HTTP, 18101 HTTPS; interni e DID dal Task 1 con grep) verificati dal Task 1.

1. **Preparazione**: applicazione `f4k-app` (`ActiveCalls`, `Extensions`, `Presence`: Elenco);
   utente `f4k-privacy` con i ruoli `tenant-admin` e `privacy-admin` dati dalla piattaforma, che
   crea `f4k-full` (`ActiveCalls: Elenco`, `PersonalData: Lettura`); destinatario avviato.
2. **Contratto**: l'OpenAPI ha esattamente le 12 rotte (filtro `…/webhooks` e
   `/api/v1/platform/webhook-networks`); f4a aggiornata con il prefisso della piattaforma.
3. **Reti della piattaforma**: `GET` vuoto; con la sessione di acme 401; `PUT` con
   `127.0.0.0/8` 422, `8.8.8.0/24` 422, tenant `nessuno` 422; `PUT` di `$SIPP_ALT_IP/32` per
   `["acme"]` → 200.
4. **Creazione**: `POST` su `f4k-app` con `http://$SIPP_ALT_IP:18100/hook?k=f4kquery` e
   `["call.*", "extension.state"]` → 201 con `secret` `whsec_…`, `status: "active"`, `Location`;
   `GET` senza `secret`; `events: ["call.nope"]` 422; su `f4k-full` `["extension.*"]` 422 su
   `events`; URL `http://127.0.0.1:18100/`, `https://169.254.169.254/`, `http://8.8.8.8/`,
   `ftp://…`, `https://u:p@example.com/` → 422 su `url`; webhook `/full` su `f4k-full` con
   `["call.*"]` → 201.
5. **Prova**: `POST …/ping` → 200, consegna `delivered`, un tentativo con `status_code: 200`; il
   destinatario ha `webhook-id` uguale all'`id` della consegna, `webhook-timestamp` entro 30 s,
   firma valida, `user-agent` `Yggdrasil-Webhooks/`, corpo `type: "webhook.ping"`.
6. **Eventi**: chiamata dal provider al DID di un interno di acme, risposta e fine → al webhook di
   `f4k-app`, in un ordine qualsiasi, `call.started`, `call.ringing`, `call.answered`,
   `call.ended` col chiamante mascherato, ed `extension.state`; al webhook `/full` gli stessi
   `call.*` col numero completo e nessun `extension.state`; `data.call.id` di `call.ended` uguale
   all'`id` di `GET /api/v1/cdr/{id}`; il registro ha le consegne `delivered` con `event_id` e
   `view` giusti; ogni firma valida.
7. **Tentativi**: comando `fail 1 503`, nuova chiamata breve → la prima consegna ha due tentativi,
   il primo con `status_code: 503`, il secondo riuscito fra 9 e 30 s dopo.
8. **Nuovo tentativo a mano**: `fail-all 500`, prova → `failed` con `status_code: 500` e un solo
   tentativo; `ok`; `POST …/deliveries/{id}/retry` → 202 `pending`, poi `delivered` entro 30 s; un
   secondo `retry` 409.
9. **TLS**: `PATCH` dell'URL a `https://f4k-ricevitore.test:18101/hook` (riga in `/etc/hosts` del
   container di prova verso `$SIPP_ALT_IP`) → prova `failed` con `error: "tls"`; CA di prova
   nell'archivio del sistema del container (`update-ca-certificates` su debian, il file
   dell'archivio su alpine: il Task 1 verifica come), `svc_restart` (il Task 1 verifica che
   cookie e token della sezione restino validi dopo il riavvio, altrimenti nuovo login), prova →
   `delivered`; URL riportato. La CA tolta alla pulizia resta nota al processo fino al riavvio
   successivo: nessuna sezione dopo la f4k usa i webhook.
10. **SSRF alla connessione**: riga `f4k-interno.test` → `$SIPP_PHONE_IP` in `/etc/hosts`, `PATCH`
    a `https://f4k-interno.test:18100/` (accettato: è un nome) → prova `failed` con
    `blocked_address`; `http://f4k-interno.test:18100/` → `blocked_address`; URL riportato.
11. **Rotazione**: `POST …/secret` → `secret` nuovo e `previous_secret_expires_at` a 24 ore; la
    prova successiva ha due firme, valide col segreto nuovo e col vecchio; con
    `{"keep_previous": false}` una firma sola.
12. **Spento e applicazione sospesa**: `PATCH {"enabled": false}`, chiamata → nessuna consegna
    nuova nel registro né al destinatario; `PATCH {"enabled": true}`; applicazione sospesa,
    chiamata → nessuna consegna; riattivata.
13. **Isolamento e permessi**: una chiamata di beta non crea consegne in acme; il token di
    `f4k-app` su `GET …/webhooks` → 403; un utente con `Applications: Elenco` su `GET …/webhooks`
    → 403; il dettaglio di una consegna di `/full` con l'amministratore di acme → `payload: null`,
    `payload_hidden: true`, con `f4k-privacy` → `payload` col numero completo.
14. **Audit e riservatezza**: voci `webhook.create`, `webhook.update`, `webhook.disable`,
    `webhook.enable`, `webhook.secret_rotate`, `webhook.ping`, `webhook.delivery_retry`,
    `webhook.delete` e `webhooks.networks.set`; i segreti (letti dai file della sezione) e
    `f4kquery` assenti dal log del servizio, dall'audit e da ogni risposta salvo creazione e
    rotazione.
15. **Pulizia** in ordine inverso, ognuna con il suo `check`: `DELETE` dei webhook 204 (il registro
    dopo 404), applicazioni, utente, reti della piattaforma vuote, destinatario fermato, righe di
    `/etc/hosts` e CA di prova tolte; in caso di `FALLITO` una funzione `f4k_restore` riporta
    almeno reti della piattaforma, `/etc/hosts` e CA (lezione della f4i e della f4j).

Non provati end-to-end (solo nei test Rust, §24): sospensione automatica (21 ore), ripresa dopo un
riavvio, coda piena, `Retry-After`.

## 26. Documenti

README (sezione «Webhook» dopo «Eventi in tempo reale»: creazione, segreto mostrato una volta,
busta, intestazioni, firma e verifica con l'esempio Python, attese, sospensione e riattivazione,
almeno una volta e deduplicazione, prova, registro e corpo nascosto, reti interne e regola
`http://`, nessun proxy; sezione della sicurezza della piattaforma con le reti dei webhook),
`packaging/README` (`f4k`, `whreceiver.py`), JOURNAL, STATE (prossima azione: pezzo 10), roadmap
(Fase 4: pezzo 9 chiuso), scomposizione (nota datata alla chiusura).

## 27. Lasciato a chi costruisce

Disposizione interna di `webhooks/`, nomi delle strutture e degli aiuti, ordine dei campi, testi
esatti dei messaggi e del pannello, strutture della coda in memoria, nomi dei test non elencati,
forma dello script del destinatario, posizione esatta della sezione nella scheda e nella pagina
della sicurezza.

## 28. Rischi

- **Coda e concorrenza**: un tenant molto attivo con un destinatario lento accumula consegne;
  difese: 1000 `pending` per webhook, 4 in volo per webhook, 32 in tutto, sospensione.
- **Risolutore di `reqwest`**: il controllo vale solo se ogni connessione passa dal risolutore
  nostro; gli IP letterali no (controllo a parte, §11.3) e un'eventuale feature HTTP/3 di
  `reqwest` non deve aprire strade diverse: il Task 2 lo prova con un test di risolutore finto.
- **Archivio dei certificati su alpine**: se il verificatore non trova l'archivio del sistema,
  ogni HTTPS fallisce con `tls`; la f4k (caso 9) lo prova sulle due immagini.
- **Volume delle scritture**: una consegna per evento per webhook in MongoDB; con il TTL e i
  limiti resta piccolo, ma un tenant con molti webhook moltiplica le scritture.
- **Prova sincrona**: tiene una richiesta HTTP aperta fino a 15 s (risoluzione e tempo massimo);
  una prova alla volta per webhook.

## 29. Approcci considerati

### 29.1 Dividere il pezzo

| | Cosa | Contro |
|---|---|---|
| A | 9a (motore e v1) e 9b (pannello, TUI, f4k) | due piani per 12 rotte; la f4k dopo |
| **B** | un pezzo solo, 8 task | un piano più lungo |

Scelta: **B**.

### 29.2 Dove sta la coda

| | Cosa | Pro | Contro |
|---|---|---|---|
| A | solo in memoria | nessuna scrittura | un riavvio perde i tentativi; il registro va comunque salvato |
| **B** | consegne in MongoDB, coda in memoria ricostruita all'avvio | sopravvive ai riavvii; il registro è la stessa collezione | una scrittura per consegna |
| C | coda solo in MongoDB interrogata a intervalli | semplice | interrogazioni continue su ogni tenant |

Scelta: **B**.

### 29.3 Formato della firma

| | Cosa | Contro |
|---|---|---|
| **A** | Standard Webhooks (`webhook-id`, `webhook-timestamp`, `webhook-signature: v1,…`) | nessuno di rilievo |
| B | intestazione nostra alla Stripe (`t=…,v1=…`) | ogni integratore scrive la sua verifica |

Scelta: **A**: librerie pronte in molti linguaggi, rotazione con più firme già prevista.

### 29.4 Reti private

| | Cosa | Contro |
|---|---|---|
| A | solo indirizzi pubblici | un centralino in sede non parla col CRM della stessa rete |
| B | reti private sempre permesse | SSRF verso la rete del fornitore in un'installazione con molti tenant |
| **C** | reti interne aperte dalla piattaforma, per tenant | una configurazione in più |

Scelta: **C**.

### 29.5 Chi gestisce i webhook

| | Cosa | Contro |
|---|---|---|
| **A** | le persone con `Applications: Scrittura` | l'integratore chiede all'amministratore di registrare l'URL |
| B | anche l'applicazione col suo token | un token rubato dirige gli eventi dove vuole; serve un permesso nuovo |

Scelta: **A**.

## 30. Ordine dei lavori

Branch `feat/phase4-webhooks` da `develop`. Regole delle memorie del progetto: test solo con
`packaging/dev/test.sh` e filtro, `--all` solo a fine pezzo, mai `cargo test` in background o in
parallelo fra agenti, worktree con `target` proprio, `cargo clean` fra i task oltre la soglia.

## 31. Task del piano (indicativi)

1. **Contratti comuni**: `yggdrasil_auth::webhook` e migrazione 5, catalogo del backup, azioni
   d'audit, `WebhooksShared` vuoto in `ServicesShared`, `WebhookTimings`, moduli v1 vuoti in
   `all_routes()` e `openapi()`, `QUERY_FIELDS`, dipendenze (`reqwest`, `hmac`), verifica di
   `test-fixtures` fuori dal rilascio; valori liberi della f4k (porte, interni, DID, modo di
   aggiungere una CA su debian e alpine).
2. **Rete e firma**: `net.rs` (classi, risolutore, client per tenant, politica dei test, radice
   di prova), `sign.rs`, `policy.rs`, test unitari. Worktree.
3. **Motore e servizio**: `registry.rs`, `store.rs`, `dispatch.rs`, `worker.rs`, avvio in
   `main.rs`, `services::webhooks`, cascata in `delete_application`, `webhooks_delivery.rs`. Dopo il
   Task 2.
4. **Rotte v1**: `api_v1/webhooks.rs`, `api_v1/platform_webhooks.rs`, `api_v1_webhooks.rs`. Dopo
   il Task 3.
5. **Pannello** (§20). Dopo il Task 3, in parallelo al 4 e al 6 (nessun testcontainer in parallelo).
6. **TUI** (§21). Dopo il Task 3.
7. **Sezione f4k** e filtro della f4a.
8. **Giri completi** su debian-12 e alpine-3.22, suite della workspace, documenti (§26).

## 32. Conteggio finale

- Rotte v1 nuove: **12** (10 del tenant con `PermissionDeclaration`, 2 della piattaforma con
  `PlatformRoute`).
- Rotte vecchie tolte: 0. Rotte interne del pannello: 0.
- Collezioni nuove: 2 (`webhooks` nel backup, `webhook_deliveries` fuori). Migrazione: utenti 5.
- Task: 8.

## 33. Scelte prese in autonomia

1. Ruling: il pezzo 9 non si divide — 12 rotte e 8 task stanno sotto le soglie di ~25 rotte e ~10
   task — costo: un piano lungo; pannello e TUI possono chiudersi dopo il motore senza toccarlo.
2. Ruling: firma nel formato Standard Webhooks (HMAC-SHA256, `webhook-id`,
   `webhook-timestamp`, `webhook-signature`, segreto `whsec_`) — librerie pronte per i
   destinatari, rotazione con più firme prevista dal formato — costo: nomi d'intestazione non
   nostri.
3. Ruling: corpo = la busta del pezzo 3, la stessa stringa del bus — «stessi eventi del pezzo 3»
   per costruzione, nessuna serializzazione in più — costo: nessun campo proprio dei webhook nel
   corpo (stanno nelle intestazioni).
4. Ruling: consegne salvate in MongoDB con la coda in memoria ricostruita all'avvio — i tentativi
   sopravvivono a un riavvio e il registro è la stessa collezione — costo: una scrittura per
   evento per webhook.
5. Ruling: i webhook li gestiscono solo le persone con `Applications: Scrittura` propria e
   l'applicazione entro i propri permessi, con la sessione — come i token: dove vanno i dati del
   tenant lo decide una persona con la sua traccia — costo: l'integratore non registra da solo il
   suo URL.
6. Ruling: nessun modulo RBAC nuovo — il webhook è parte dell'applicazione — costo: chi gestisce
   le applicazioni gestisce anche i webhook.
7. Ruling: segreto generato dal server, mostrato una volta, rotazione con il precedente valido 24
   ore (facoltativo) — nessun segreto debole scelto a mano, cambio senza perdere eventi — costo:
   un segreto perso si ruota, non si rilegge.
8. Ruling: segreto in chiaro in MongoDB, protetto dal backup cifrato — serve a firmare, come la
   password SMTP e le password SIP; il portafoglio è della Fase 6 — costo: chi legge MongoDB legge
   i segreti (come le altre credenziali di oggi).
9. Ruling: almeno una volta, senza ordine, 4 consegne in volo per webhook — un evento vecchio in
   attesa non blocca i nuovi — costo: il destinatario deduplica su `webhook-id` e ordina da sé.
10. Ruling: 8 tentativi con attese 10 s, 1 min, 5 min, 30 min, 2 h, 6 h, 12 h (±10%), `Retry-After`
    fino a 1 ora — copre un guasto di quasi un giorno e il primo nuovo tentativo è abbastanza
    vicino da provarlo end-to-end — costo: un evento arriva fino a 21 ore dopo.
11. Ruling: sospensione dopo 10 consegne fallite di fila, riattivazione solo a mano — un
    destinatario morto smette di consumare risorse, uno che sbaglia ogni tanto no — costo: un
    destinatario fermo per un giorno va riattivato e le consegne ritentate a mano.
12. Ruling: indirizzi in tre classi (vietati, interni, pubblici) con una tabella nostra, IPv4
    contenuti negli IPv6 compresi — `is_global` non è stabile e la tabella si prova riga per riga
    — costo: la tabella va tenuta quando nascono nuovi intervalli speciali.
13. Ruling: reti interne aperte solo dalla piattaforma, per tenant, mai loopback, link-local o
    multicast — un centralino in sede deve poter parlare col CRM della sua rete senza aprire la
    rete del fornitore a tutti i tenant — costo: una rotta e una schermata in più.
14. Ruling: controllo degli indirizzi nel risolutore a ogni connessione, rifiuto se anche un solo
    indirizzo è vietato, IP letterali controllati a parte, nessun redirect, nessun proxy
    d'ambiente — chiude il *DNS rebinding*, i redirect verso l'interno e il proxy che salta i
    controlli — costo: un'installazione che esce solo da un proxy non può usare i webhook
    (backlog).
15. Ruling: `http://` solo verso reti interne aperte; verso Internet solo HTTPS con certificato
    verificato — la scomposizione chiede HTTPS e in rete locale un CRM spesso non ha TLS — costo:
    eventi in chiaro sulla rete locale, scelta dell'amministratore della piattaforma.
16. Ruling: un client HTTP per tenant con il risolutore che legge le reti aperte a ogni
    risoluzione — le reti dipendono dal tenant e un cambio vale subito — costo: un pool di
    connessioni per tenant.
17. Ruling: tempi 5 s di connessione e 10 s in tutto, corpo della risposta letto al più per 4 KiB
    e scartato — un destinatario lento non tiene occupato il motore e nulla di suo resta nel
    database — costo: un destinatario che risponde dopo 10 s vede nuovi tentativi.
18. Ruling: vista dei numeri e permesso del tipo decisi alla creazione della consegna e
    ricontrollati a ogni tentativo; un corpo con i numeri non più permessi si cancella, non si
    rimaschera — nessun numero a chi ha perso il permesso, senza salvare due corpi — costo: in un
    cambio di permessi qualche consegna si perde (`cancelled` `forbidden`).
19. Ruling: 1000 consegne `pending` per webhook, oltre `dropped` nel registro, ritentabili —
    memoria e database limitati senza perdere la traccia — costo: dopo un guasto lungo su un
    tenant molto attivo alcuni eventi vanno ritentati a mano.
20. Ruling: registro con TTL di 7 giorni, fuori dal backup, corpo visibile solo con
    `PersonalData: Lettura` o se mascherato — contiene numeri come il CDR — costo: un
    amministratore senza `PersonalData` non vede il corpo delle consegne con i numeri.
21. Ruling: prova sincrona `webhook.ping`, un tentativo, fuori dal catalogo e dal conteggio della
    sospensione, possibile anche a webhook spento — l'integratore verifica firma e rete prima di
    accendere — costo: un tipo che compare solo nella prova.
22. Ruling: reti della piattaforma come lista intera con `PUT` su
    `/api/v1/platform/webhook-networks` — politica piccola che si legge e si scrive tutta insieme,
    come le sotto-risorse a lista di 7a — costo: due amministratori che salvano insieme si
    sovrascrivono.
23. Ruling: stato condiviso dei webhook in `ServicesShared`, non in `AppState` — come il bus:
    `AppState` si costruisce a mano in molti test — costo: i webhook stanno accanto ai servizi di
    chiamata.
24. Ruling: nessuna sezione `webhooks` di OpenAPI 3.1; contratto nella descrizione del tag e nel
    README, schemi della busta e della prova nei componenti — `utoipa` 5 non la genera dai tipi e
    una descrizione a mano diverge dal codice — costo: un client generato non ha la richiesta in
    uscita come operazione.
25. Ruling: query dell'URL mai in log e audit (solo l'origine) — spesso porta un token del
    destinatario — costo: dal log non si distinguono due webhook sulla stessa origine se non per id.
26. Ruling: pannello cambiato in tre punti (sezione nella scheda dell'applicazione, pagina del
    webhook, reti nella sicurezza della piattaforma), solo rust-ui — «tutto da API, pannello e TUI»
    per ciò che si configura (§13 del pezzo 3) — costo: una pagina e una rotta del pannello nuove.
27. Ruling: f4k con il destinatario nel container «alt» in HTTP su rete aperta e in HTTPS con una
    CA di prova aggiunta all'archivio del sistema e un riavvio — prova reale di firma, tentativi,
    TLS e SSRF senza servizi esterni — costo: un riavvio del servizio nella sezione; sospensione,
    ripresa e coda piena solo nei test Rust.
28. Ruling: nessuna ADR — nessuna dipendenza fuori dallo stack (`reqwest` e `hmac` sono già nel
    `Cargo.lock`) e la scomposizione prevede i webhook — costo: se la politica SSRF si rivelasse
    insufficiente in un caso reale, ci si ferma e si chiede (kickoff §16).
