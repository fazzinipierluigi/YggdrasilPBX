# Web CTI dell'utente (Fase 4, pezzo 11) — spec

Data: 2026-12-13. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 11 — Web CTI dell'utente», decisioni 3, 8 e 10, criteri d'uscita 5 e 6, «Regole comuni a
tutti i pezzi». Servizi riusati: comandi sulle chiamate (spec del pezzo 5,
`…-call-commands-design.md`, §9.2 `CallScope::Only` e la nota del Task 8), presenza e non
disturbare (spec del pezzo 6, `…-presence-dnd-design.md`, §9.2 `PresenceScope::Only`), bus degli
eventi (spec del pezzo 3, `…-events-design.md`, §6, §10, §11.3), token personali (spec del pezzo
10, `…-personal-tokens-design.md`, §10 e la nota del §32), rotte interne del pannello (spec di 7b,
§16), storico (pezzo 2), segreteria (Fase 2 e 7b). Parte da `develop` (HEAD `fe3a309`, merge del
pezzo 10) dopo i commit di questa spec e del suo piano; branch `feat/phase4-web-cti`. Seed delle
ACL **14**, un modulo RBAC nuovo, **nessuna** migrazione degli utenti, nessuna collezione nuova,
nessuna ADR. Sezione di prova nuova **f4m**.

Conteggio (§30): **0 rotte v1** nuove, **2 rotte interne del pannello** nuove (WebSocket degli
avvisi e audio della segreteria), **1 pagina** del pannello, **15 server function**, 10 rotte v1
esistenti che cambiano guardia per i token personali, 8 task. Sotto le soglie (~25 rotte, ~10
task): **il pezzo 11 non si divide** (Ruling 1).

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta nostra]** e raccolte in fondo (§34) nel formato
`N. Ruling: <scelta> — <perché> — <costo se sbagliata>`.

## 1. Perché

I pezzi 3-6 e 10 hanno dato agli sviluppatori eventi, comandi, presenza e chiavi personali. Chi
sta alla scrivania non scrive programmi: vuole vedere se il suo telefono è libero, mettersi in
«non disturbare» senza cercare il codice `*76`, chiamare un cliente dalla rubrica senza comporre il
numero, mettere in attesa e passare una chiamata a un collega, ritrovare la chiamata persa di
stamattina e ascoltare il messaggio che gli hanno lasciato. La Web CTI è il primo prodotto costruito
sopra la piattaforma della Fase 4 (scomposizione, «Perché»), con il login del pannello (decisione
3) e un permesso suo (decisione 10).

Successo (criteri 5 e 6 della scomposizione, senza WebRTC che è il pezzo 12): Mario, interno 166,
con un ruolo che gli dà **solo** `WebCti: Scrittura`, entra con il login del pannello e atterra su
«Il mio telefono»; attiva il non disturbare e il telefono lo mostra (pezzo 6); cerca «Rossi» in
rubrica e con un clic fa squillare il suo telefono e poi il cliente; mette in attesa, riprende,
trasferisce al 167; vede la chiamata comparire e sparire senza ricaricare la pagina; nello storico
trova la chiamata persa, la richiama con un clic; ascolta il messaggio in segreteria, che passa fra
i letti; non vede mai una chiamata, un messaggio o un contatto personale di un collega.

## 2. Obiettivi

1. **Permesso** (§6): modulo RBAC nuovo `WebCti` («Web CTI»), seed 14, solo `Scrittura`
   significativo.
2. **Pagina** «Il mio telefono» (§8) nel gruppo «Personale» del pannello: stato del proprio
   interno, presenza e non disturbare, chiamate in corso con i comandi, composizione, contatti
   (rubrica e personali), storico personale, segreteria. Solo componenti e blocchi rust-ui.
3. **Proprio interno** (§7): ogni azione e ogni dato valgono solo per l'interno legato all'utente
   (`extensions.user_id`), deciso dal server dalla sessione, mai da un argomento.
4. **Tempo reale** (§10): rotta interna WebSocket con la sessione, sul bus del pezzo 3, che manda
   **avvisi** filtrati sul proprio interno; la pagina rilegge lo stato con una server function.
5. **Chiamata con un clic** (§11), **controllo** (§12), **storico** (§13), **segreteria con
   ascolto** (§14) sui servizi esistenti.
6. **Token personali** (§15): `WebCti: Scrittura` apre ai token personali i comandi sulle chiamate e
   la scrittura della presenza **sul proprio interno**, anche senza `CallControl` e `Presence`.
7. **Prova end-to-end f4m** (§24) su debian-12 e alpine-3.22.

## 3. Non obiettivi (questo pezzo)

- **WebRTC** (softphone nel browser, rispondere dalla pagina): pezzo 12. Qui solo il punto
  d'aggancio (§16).
- **Rispondere** a una chiamata in arrivo dalla pagina: senza WebRTC risponde il telefono.
- **Chiamate di gruppo, coda e follow-me prima della risposta**: la pagina mostra «Squilla» sullo
  stato dell'interno, ma la chiamata entra nell'elenco quando l'interno ne è parte (§9.3,
  Ruling 9).
- **Presenza dei colleghi** (pannello dei BLF, «chi è libero»): resta del modulo `Presence` e della
  console operatore della Fase 7 **[scelta nostra]**.
- **Download** dei messaggi vocali, **inoltro** per email, **saluti** della casella e **PIN** dalla
  pagina: backlog della Fase 11 (Ruling 13).
- **Modifica** dei contatti (rubrica o personali) dalla pagina: la Web CTI li legge; i personali si
  gestiscono in «I miei contatti».
- **Note** e **etichette** sulle chiamate dello storico, **esportazione** dello storico personale:
  backlog.
- **TUI**: nessuna schermata (Ruling 16).
- **Rotte v1 nuove** («il mio storico», «la mia segreteria»): nessuna; i programmi usano le rotte
  di oggi con i loro permessi (Ruling 17).
- **Postazioni condivise**: il proprio interno è quello legato, non la postazione occupata (Ruling
  10 del pezzo 10, ripreso).
- Le voci del backlog della Fase 11 lasciate dai pezzi 1-10 restano nel backlog.

## 4. Anti-obiettivi

- Un utente che dalla pagina vede o comanda una chiamata di cui il suo interno non è parte, ascolta
  un messaggio di un'altra casella, legge i contatti personali di un altro, vede lo storico di un
  altro interno.
- Un interno scelto dal browser: il numero dell'interno non è mai un argomento delle server
  function né un segmento delle rotte interne della Web CTI.
- Un WebSocket che porta numeri, nomi o eventi di altri interni al browser, o che resta aperto dopo
  il logout, la disattivazione dell'utente o la perdita del permesso oltre la rilettura (§10.5).
- Un controllo nativo (`<audio controls>`, `<input type=date>`, `<select>`) o un markup a mano al
  posto di un componente rust-ui.
- Un messaggio d'errore con il testo di serde, MongoDB, ARI o di una libreria: al browser solo i
  testi chiusi di §19.
- Un permesso `WebCti` che allarga ciò che una sessione fa sulla v1 o ciò che un token personale fa
  fuori dal proprio interno.
- Lo storico del precedente titolare di un interno mostrato al nuovo (§13.2).

## 5. Stato attuale

Verificato nel codice il 2026-12-13 (HEAD `fe3a309`):

- **RBAC** (`yggdrasil_acl::module`): `Module` con 23 varianti, ultima `PersonalTokens`;
  `label_it`, `description_it`; `grantable_to_applications` (falso per `Users`, `Applications`,
  `PersonalTokens`), `grantable_to_personal_tokens` (falso per gli stessi tre). Seed delle ACL
  (`yggdrasil_acl::seed::SEED_MIGRATIONS`) alla versione 13 (`PERSONAL_TOKENS_GRANTS`:
  `tenant-admin` `Scrittura`, `privacy-admin` `Nessuno`, con `up` idempotente e `down` che toglie
  il modulo da tutti i ruoli). `USER_MIGRATIONS` alla 6. Solo due ruoli di sistema
  (`tenant-admin`, `privacy-admin`).
- **Comandi** (`services::call_control`): `CallScope { All, Only(String) }`,
  `scope_of(caller, needed) -> Result<CallScope, ScopeDenied>` (`Personal` → `Only` sul proprio
  interno, `ExtensionRequired` senza), `effective_extension`, `click_to_call`, `hangup`, `hold`,
  `resume`, `transfer(…, mode: TransferMode)`, `complete`, `cancel`, `list`, `get`, tutte con
  `actor` e `scope`; con `Only` il servizio filtra con l'istantanea degli eventi (`in_snapshot`:
  chi chiama, chi è chiamato, chi ha risposto) e `held_by`. Rifiuti con codice e testo nostro
  (`extension_not_allowed`, `call_not_controllable`, `click_to_call_pending`, `too_many_pending`,
  `not_a_party`). Limiti del click-to-call: 1 in avvio per interno, 10 per tenant.
- **Presenza** (`services::presence`): `PresenceScope { All, Only(String) }`,
  `scope_of(caller, needed, write)`, `get`, `list`, `set_dnd`, `set_status`, `patch`, con
  `PresenceSource { Phone, Api, Panel, Tui, Sync }` e `PresenceStatus { Available, Away, Meeting,
  Break, OutOfOffice }` («Disponibile», «Assente», «In riunione», «In pausa», «Fuori ufficio»).
  Audit `presence.dnd`, `presence.status`.
- **Bus** (`events::bus::EventBus`): `subscribe()` (broadcast di `PublishedEvent { seq, id,
  tenant, kind, full, masked }`), `snapshot(tenant)` (chiamate aperte `(full, masked)`, stati
  degli interni, presenza, `available`), `extension_state(tenant, n)`, `credential_notices()`,
  `try_connect`. Catalogo: 7 tipi `call.*`, `extension.state` (con `registered`, `status`
  `offline|idle|ringing|busy`, `ringing`, `dnd`, `desk`), `presence.changed`.
- **WebSocket v1** (`events/ws.rs`): accetta Bearer o sessione con il controllo d'origine anche sul
  `GET` (`ui_auth::cross_site_headers`); tipi per permesso (`call.*` con `ActiveCalls: Elenco`).
- **Storico** (`services::cdr`): `search_page(state, ctx, CdrFilter, PageRequest,
  numbers_visible)` a cursore (`started_at`, `_id`); `CdrFilter { number, numbers_allowed,
  default_country, from, to, direction, outcome }`; `CdrRecord.search_extensions` con l'indice
  `search_extensions_1_started_at_-1`.
- **Segreteria** (`services::voicemail`): `messages(state, ctx, number, numbers_visible)`,
  `locate(…, id) -> MessageRef`, `audio(…, MessageRef, user, AudioUse)` (scrive l'audit
  `voicemail.listen`), `move_message(…, target: Folder)` («segna letto» = `Old`),
  `delete_message`; `Modified` se la riga è cambiata. La rotta interna di oggi
  (`panel_files.rs`, `…/voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio`) chiede
  `Voicemail: Elenco` più `PersonalData: Lettura`.
- **Legame utente-interno**: `extensions.user_id` (uno a uno), `services::extensions::set_user_link`,
  `yggdrasil_telephony::contacts::personal::extension_of(db, user_id)`.
- **Contatti**: `services::contacts::list_page`, `services::personal_contacts::list_page`.
- **Pannello**: pagine in `yggdrasil-ui/src/pages`, server function dichiarate in `UI_SERVER_FNS`
  e pagine in `UI_PAGES` (`ui_auth.rs`, `UiAccess::{Tenant(..), TenantSelf, …}`, sonda
  `tests/ui_server_fn_access.rs`, inventario `ui_routes_declared`); gruppo «Personale» con «I miei
  contatti» e «I miei token» (`layout.rs`, `tenant_nav_groups`); atterraggio dopo il login in
  `login::landing_path` (dashboard con `Stato: Lettura`, altrimenti «I miei contatti»); tempo
  reale solo a polling (`pages::manage::polled_every`); lettore audio senza controlli nativi
  `pages::sounds::ListenButton`. `web-sys` senza le feature `WebSocket`, `MessageEvent`,
  `CloseEvent`.
- **Token personali** (pezzo 10): `V1Caller::Personal(PersonalPrincipal { extension, … })`; la
  guardia di rotta `v1_permission(module, level)` chiede `caller.permits(module, level)`.
- **End-to-end**: ultima sezione `f4l` in `packaging/test/in-container-test.sh` (`[f4l]=16c` in
  `e2e_select`), lanciata da `packaging/install-test.sh`; client WebSocket `/root/f4c-ws.py` della
  f4c; telefoni `vmphone.py` della f4e e della f4l.

## 6. Permesso `WebCti`

### 6.1 Modulo

Modulo RBAC nuovo **`WebCti`** (nome JSON `"WebCti"`, etichetta «Web CTI», descrizione «Pagina
dell'utente per il proprio interno: presenza, chiamate, storico e segreteria.»), in fondo a
`Module::ALL`, che passa a **24**. Solo **`Scrittura`** ha effetto: apre la pagina e tutte le sue
azioni; `Nessuno`, `Elenco` e `Lettura` valgono «nessun accesso», detto nella descrizione
dell'OpenAPI (`GET /api/v1/permissions/modules`) e nel README **[scelta nostra]** (Ruling 2).

- **Livello usato**: quello effettivo della sessione, come ogni pagina del pannello
  (`UiAccess::Tenant`, ruoli assegnati e breakglass). Il breakglass non allarga nulla: la pagina
  agisce comunque solo sul proprio interno.
- `grantable_to_applications(WebCti)` = **falso** (un'applicazione non ha un interno proprio);
  `grantable_to_personal_tokens(WebCti)` = **vero** (§15).
- L'editor dei ruoli lo mostra da solo (generato da `Module::ALL`); l'editor delle applicazioni no;
  l'editor dei permessi dei token personali sì.

### 6.2 Seed 14

Passo `version: 14` di `SEED_MIGRATIONS`, descrizione «modulo WebCti: Scrittura a tenant-admin,
Nessuno a privacy-admin», costante `WEB_CTI_GRANTS`, funzioni `grant_web_cti_to_builtin_roles`
(idempotente, `$push` solo se manca, come le 12 e 13) e `revoke_web_cti_from_all_roles` (`down`,
`$pull` da tutti i ruoli), `WEB_CTI_MODULES = ["WebCti"]`. Anche `tenant_admin()` e
`privacy_admin()` del seed 1 imparano la voce (per un tenant nuovo), come i moduli precedenti.

### 6.3 A chi va

Solo il seed (Ruling 3): `tenant-admin` ce l'ha, `privacy-admin` no. **Nessun ruolo di sistema
nuovo**: l'amministratore crea un ruolo personalizzato (proposta nel README: «Scrivania» con
`WebCti: Scrittura`, eventualmente `PersonalTokens: Scrittura`) e lo assegna. Nessuna migrazione
degli utenti; nessun dato nuovo.

## 7. Proprio interno

- **Definizione**: l'interno con `user_id` uguale all'utente della sessione
  (`extension_of(db, user_id)`), letto a **ogni** server function e a ogni rilettura del WebSocket
  (§10.5), mai messo in cache nel browser come autorità.
- **Ambiti**: le server function chiamano i servizi con `CallScope::Only(<interno>)` e
  `PresenceScope::Only(<interno>)`, **anche** se l'utente ha `CallControl` o `Presence` sul tenant
  (Ruling 5): la Web CTI è la pagina del proprio interno; le altre pagine restano dove sono.
- **Senza interno**: ogni server function che agisce o legge dati dell'interno risponde con
  `ManageError` di codice `extension_required` (testo §19); la panoramica risponde con
  `extension: None` (§8.2) e la pagina mostra lo stato vuoto di §8.9.
- **Interno cambiato** fra due richieste: vale quello letto nella richiesta; il WebSocket lo
  rilegge (§10.5) e la pagina si aggiorna.

## 8. Cosa vede e fa l'utente

### 8.1 Pagina, accesso e navigazione

- Rotta del pannello **`/:tenant/admin/me/phone`** (in `app.rs`), titolo **«Il mio telefono»**,
  `UiPage { path: "/{tenant}/admin/me/phone", access: UiAccess::Tenant(WEB_CTI_SCRITTURA),
  operation: "ui.my_phone" }`. Senza permesso, il comportamento delle altre pagine con permesso
  (stessa guardia).
- Voce **«Il mio telefono»** (icona nuova `NavIcon::MyPhone`) **in cima** al gruppo «Personale»,
  solo con `WebCti: Scrittura` (`Permissions` di `server/manage.rs` impara `web_cti`).
- **Atterraggio** (`login::landing_path`): con `Stato: Lettura` la dashboard come oggi; altrimenti
  con `WebCti: Scrittura` «Il mio telefono»; altrimenti «I miei contatti» (Ruling 4).
- Testi in `yggdrasil-ui/src/cti.rs` (costanti), tipi e firme delle server function in
  `yggdrasil-ui/src/server/cti.rs`, pagina in `yggdrasil-ui/src/pages/cti.rs`.

### 8.2 Struttura

Dall'alto (`PageHeader` del progetto, poi le sezioni; ogni sezione è un componente proprio, così
il pezzo 12 ne aggiunge uno, §16):

1. `PageHeader`: titolo «Il mio telefono», descrizione «Interno {numero} · {nome dell'interno}»
   (senza interno: «Nessun interno collegato»).
2. `Alert` di stato del collegamento in tempo reale, solo quando serve (§10.6).
3. Prima riga, due `Card`:
   - **«Il mio interno»** (§8.3);
   - **«Presenza»** (§8.4).
4. `Card` **«Chiamate in corso»** (§8.5) con la composizione (§8.6) in testa.
5. `Tabs` con tre schede: **«Contatti»** (§8.7), **«Storico»** (§13), **«Segreteria»** (§14), con
   il numero dei messaggi nuovi in un `Badge` nell'etichetta della scheda quando è > 0.

Dati iniziali dalla server function `ui_cti_overview` (§9.1) con `ssr=SsrMode::Async` come le
altre pagine; le schede leggono i loro dati alla prima apertura.

### 8.3 «Il mio interno»

- `Status` (componente rust-ui) con il testo: «Libero» (`idle`), «Squilla» (`ringing` o
  `ringing: true`), «Occupato» (`busy`), «Non raggiungibile» (`offline`).
- Riga «Telefono»: «Registrato» o «Non registrato» (`registered`).
- Se `desk` c'è: «Occupi la postazione {desk}».
- Se il bus non è disponibile (`available: false`): `Badge` «Stato non aggiornato» con `Tooltip`
  «Il centralino non risponde: lo stato potrebbe essere vecchio.»

### 8.4 «Presenza»

- `Switch` **«Non disturbare»** con la descrizione «Le chiamate vanno alla destinazione di
  "nessuna risposta" del tuo interno.»; cambia con `ui_cti_set_dnd`. Notifica (`sonner`): «Non
  disturbare attivato.» / «Non disturbare disattivato.» Sotto, in piccolo, «Cambiato {data relativa}
  da {origine}» con le origini «telefono», «API», «pannello», «TUI», «sincronizzazione».
- `Select` **«Stato»** con le cinque etichette di `PresenceStatus::label_it`; cambia con
  `ui_cti_set_status`. Notifica: «Stato aggiornato.»
- Durante la richiesta il controllo è disabilitato; un errore rimette il valore precedente e mostra
  il testo di §19 in un `Alert` della `Card`.

### 8.5 «Chiamate in corso»

`Table` (righe di `CtiCall`, §9.1), ordinate per inizio:

| Colonna | Contenuto |
|---|---|
| Con | nome (se c'è) e numero dell'altra parte; per un interno «Interno 167 · Anna Bianchi» |
| Verso | «In arrivo» o «In uscita» rispetto al proprio interno |
| Stato | `Badge`: «Squilla», «In conversazione», «In attesa», «In consultazione», «Trasferimento in corso» |
| Durata | dal `answered_at` (minuti:secondi, aggiornata ogni secondo nel browser), «—» prima della risposta |
| Azioni | `Button` (§12) |

- Stato vuoto: `Empty` con titolo «Nessuna chiamata in corso» e descrizione «Componi un numero o
  scegli un contatto per chiamare.»
- Una chiamata dell'istantanea non registrata nel controllo (servita dal ripiego `Dial()` del pezzo
  4) compare **senza azioni** con il `Badge` «Non comandabile» e il `Tooltip` «Questa chiamata
  non passa dal centralino: si comanda solo dal telefono.» (Ruling 8).
- Consultazione aperta dal proprio interno: sotto l'altra parte, «Consultazione con {numero}»
  («risponde» quando `answered`).

### 8.6 Composizione

In testa alla `Card` delle chiamate: `InputGroup` con `Input` (segnaposto «Numero o interno»,
`inputmode="tel"`, al più 40 caratteri) e `Button` «Chiama» (§11). Invio sulla tastiera = «Chiama».
Mentre la richiesta è in corso il bottone mostra `Spinner` ed è disabilitato. Successo: l'`Input` si
svuota e compare la notifica «Chiamata avviata: risponde prima il tuo telefono.»

### 8.7 «Contatti»

- `Tabs` interne (o un `Select`, scelta del costruttore purché rust-ui) fra **«Rubrica aziendale»**
  e **«I miei contatti»**; `Input` di ricerca («Cerca per nome, azienda o numero») con attesa di
  300 ms dopo l'ultimo tasto.
- `Table`: Nome, Azienda, Numeri. Ogni numero è un `Button` (variante `ghost`, piccolo) con il
  numero come testo e l'icona del telefono; un clic = click-to-call (§11). Un numero non
  componibile dopo la pulizia (§11.2) si mostra come testo, senza bottone.
- «Carica altri» (`Button`) a cursore, 50 per pagina.
- Stati vuoti: «Nessun contatto in rubrica.» / «Non hai contatti personali.» (con link «Vai a I
  miei contatti») / «Nessun contatto corrisponde a «{ricerca}».»

### 8.8 Storico e segreteria

§13.4 e §14.3.

### 8.9 Senza interno

La pagina mostra solo il `PageHeader` e un `Empty` con titolo **«Nessun interno collegato»** e
descrizione **«Chiedi all'amministratore di collegare un interno al tuo utente: poi qui vedrai le
chiamate, potrai telefonare con un clic e ascoltare la segreteria.»** Il WebSocket resta aperto
(§10.3): quando l'amministratore collega l'interno, la pagina si completa da sola entro la
rilettura (30 s).

## 9. Fonti dati e servizi

### 9.1 Panoramica

`services::cti` (modulo nuovo, sottile: le regole restano nei servizi di oggi):

```text
own_extension(ctx, user_id) -> Result<Option<OwnExtension { number, name }>, ServiceError>
overview(state, ctx, user_id) -> Result<CtiOverview, ServiceError>

CtiOverview {
    extension: Option<OwnExtension>,
    state: Option<ExtensionStateData>,      // bus: extension_state(slug, n)
    available: bool,                          // bus: snapshot(slug).available
    presence: Option<PresenceView>,           // presence::get(…, Only(n), n)
    calls: Vec<CtiCall>,                      // §9.3
    voicemail_new: u32,                       // §14; 0 senza casella
}
CtiCall {
    id, direction: In | Out, other: CtiParty { kind, number, name },
    state: Ringing | Talking | Held | Consulting | Transferring,
    held_by_me: bool, consultation: Option<{ to, answered }>,
    started_at, answered_at: Option<_>, controllable: bool,
}
```

Le viste verso il browser sono tipi di `yggdrasil-ui::server::cti` (`CtiOverviewView`,
`CtiCallView`, …) con date in RFC 3339; il server le compone da `CtiOverview`.

### 9.2 Servizi riusati

| Dato o azione | Servizio | Ambito / vista |
|---|---|---|
| stato dell'interno | `EventBus::extension_state`, `snapshot().available` | proprio interno |
| presenza | `presence::get`, `set_dnd`, `set_status` | `PresenceScope::Only(n)`, origine `Panel` |
| chiamate e comandi | `call_control::list`, `click_to_call`, `hangup`, `hold`, `resume`, `transfer`, `complete`, `cancel` | `CallScope::Only(n)`, `numbers_visible = true` |
| chiamate non comandabili | `EventBus::snapshot().calls` filtrate con lo stesso predicato di `in_snapshot` (reso `pub(crate)`) | `full` |
| rubrica | `contacts::list_page` | sola lettura |
| contatti personali | `personal_contacts::list_page` | utente della sessione |
| storico | `cdr::search_page` con il filtro nuovo `extension` (§13) | `numbers_visible = true` |
| segreteria | `voicemail::messages`, `locate`, `audio`, `move_message`, `delete_message` | casella del proprio interno, `numbers_visible = true` |

### 9.3 Quali chiamate

Una chiamata è **del proprio interno** se, nella vista `full` dell'istantanea, il proprio interno è
chi chiama, chi è chiamato o chi ha risposto (`in_snapshot`), oppure se l'ha messa in attesa
(`held_by`): la stessa regola di `CallScope::Only` del pezzo 5, così ogni chiamata visibile è anche
comandabile e viceversa (Ruling 9). Le chiamate di un gruppo, una coda o un follow-me che fanno
squillare l'interno entrano nell'elenco quando l'interno risponde; prima la `Card` «Il mio interno»
dice «Squilla».

### 9.4 Numeri in chiaro

Nella Web CTI i numeri e i nomi delle **proprie** chiamate, dei **propri** messaggi e del
**proprio** storico sono in chiaro, anche senza `PersonalData: Lettura` (Ruling 6): sono i dati che
il telefono dell'utente mostra già sul display. `PersonalData` continua a governare ciò che si vede
delle chiamate **degli altri** nelle pagine del tenant.

## 10. Tempo reale

### 10.1 Rotta

Rotta interna del pannello **`GET /{tenant}/cti/events`** (WebSocket), dichiarata come `PanelRoute`
con il motivo «avvisi in tempo reale della Web CTI, solo con la sessione», in un modulo nuovo
`crates/yggdrasil-server/src/cti_routes.rs` montato accanto a `panel_files::router` (fuori dal
middleware che rimanda al login: un WebSocket risponde con lo stato HTTP). Il percorso non porta
l'interno.

### 10.2 Apertura

Prima dell'upgrade, in quest'ordine:
1. tenant del percorso esistente e attivo, altrimenti **404**;
2. `Authorization` presente → **401** (un Bearer qui non vale mai);
3. `ui_auth::cross_site_headers` vero (origine diversa o `Sec-Fetch-Site: cross-site`) → **403**;
4. cookie di sessione valido **del tenant del percorso**, senza obbligo di cambio password,
   altrimenti **401**;
5. livello effettivo `WebCti` < `Scrittura` → **403**;
6. al più **5** connessioni per utente (chiave `cti:<user_id>` nel contatore del bus,
   `try_connect`), e il tetto per tenant di oggi; oltre → **429**.

Corpo delle risposte d'errore: testo semplice breve in italiano, mai dettagli.

### 10.3 Messaggi

Solo dal server al client, JSON testuale con `type` **[scelta nostra]** (Ruling 7):

| Messaggio | Quando |
|---|---|
| `{"type":"hello","extension":"166"}` (o `null`) | all'apertura e quando l'interno legato cambia |
| `{"type":"changed","topics":["calls","extension","presence"]}` | un evento riguarda il proprio interno; `topics` è il sottoinsieme toccato |
| `{"type":"resync"}` | il ricevitore del bus ha perso eventi (`RecvError::Lagged`) o `available` è cambiato |
| `{"type":"heartbeat"}` | ogni 25 s senza altri messaggi |

Nessun numero, nome o id di chiamata nei messaggi: la pagina, a ogni `changed`, `hello` o `resync`,
chiama `ui_cti_overview` (§9.1) con un'attesa di 150 ms che raccoglie gli avvisi vicini. Il server
raccoglie a sua volta gli avvisi: al più un messaggio ogni 200 ms per connessione, con l'unione dei
`topics`. Un messaggio del client chiude con **1008** (`policy violation`); i ping del protocollo
WebSocket ricevono il pong come oggi.

### 10.4 Filtro

Per ogni `PublishedEvent` del tenant, sulla busta `full` (funzione pura
`services::cti::topic_of(kind, data, own, held_by_me) -> Option<Topic>`, testata da sola):
- `call.*`: `calls` se `in_snapshot(data.call, own)`, oppure se l'id della chiamata è fra quelli
  già avvisati alla connessione (così arriva anche il `call.ended` e il passaggio di mano di un
  trasferimento), oppure se il registro dice `held_by == own`; l'insieme degli id avvisati si
  svuota al `call.ended`;
- `extension.state` con `data.extension == own`: `extension`;
- `presence.changed` con `data.extension == own`: `presence`;
- tutto il resto: niente.

Eventi di altri tenant: scartati per primi (`tenant != slug`).

### 10.5 Rilettura e chiusura

Ogni **30 s** e subito su `credential_notices` del tenant (che il pezzo 10 manda già dopo
disattivazione, cancellazione, ruoli cambiati e ruoli modificati), la connessione rilegge sessione,
livello `WebCti` e interno legato:
- sessione assente o scaduta (logout, password cambiata altrove, utente disattivato o cancellato) →
  chiusura **4401** motivo `session_ended`;
- `WebCti` sotto `Scrittura` → chiusura **4403** motivo `forbidden`;
- interno legato diverso → `hello` con il nuovo valore (e il filtro passa al nuovo interno);
- spegnimento del server → **1001**.

### 10.6 Riconnessione nel browser

Client WebSocket nella pagina (`web_sys::WebSocket`; feature nuove di `web-sys`: `WebSocket`,
`MessageEvent`, `CloseEvent`), aperto solo nel browser dopo l'idratazione, chiuso quando si lascia
la pagina:
- chiusura inattesa o 60 s senza messaggi → nuovo tentativo dopo 1, 2, 4, 8, 15, 30 s (poi sempre
  30 s), con ±20% di variazione casuale; a ogni riapertura riuscita, `ui_cti_overview`;
- mentre è chiuso: `Alert` (variante di avviso) «Aggiornamento in tempo reale interrotto: nuovo
  tentativo fra {n} secondi.» e polling di `ui_cti_overview` ogni **10 s**;
- con il WebSocket aperto resta un polling di sicurezza ogni **60 s**;
- **4401**: navigazione al login del tenant; **4403**: la pagina sostituisce il contenuto con
  l'`Alert` «Non hai più accesso alla Web CTI.»; **429**: `Alert` «Hai troppe finestre della Web
  CTI aperte: chiudine una.» e nessun nuovo tentativo automatico.

## 11. Chiamata con un clic

### 11.1 Server function

`ui_cti_dial(tenant, to)`: `call_control::click_to_call(state, ctx, actor, &CallScope::Only(n),
None, &dialable(to)?, true)`; squilla prima il proprio interno, poi parte la chiamata verso `to` con
classe di servizio, CallerID e regole d'uscita dell'interno (pezzo 5, invariato). Origini nella
pagina: la composizione (§8.6), i numeri dei contatti (§8.7), «Richiama» dello storico (§13.4), il
chiamante di un messaggio (§14.3).

### 11.2 Pulizia del numero

Funzione pura `services::cti::dialable(raw) -> Result<String, ServiceError>`: `trim`, toglie spazi,
`-`, `.`, `/`, `(`, `)`; il risultato deve soddisfare `call_control::valid_target`
(`^\+?[0-9*#]{1,32}$`), altrimenti 422 su `to` (testo §19). Nessuna traduzione di prefissi: il
numero va com'è alle rotte d'uscita, come dal telefono. Per lo storico si usa `e164` dell'altra
parte se c'è, altrimenti `number`.

### 11.3 Errori

Dal servizio, con i testi di §19: senza interno `extension_required`; interno che non può avviare
un click-to-call (postazione, context mancanti, endpoint chiuso) 422 su `extension`;
`click_to_call_pending`; `too_many_pending`; ARI irraggiungibile 503. L'audit è quello del pezzo 5
con l'attore della sessione.

## 12. Controllo della chiamata

### 12.1 Comandi

| Bottone | Quando | Server function | Servizio |
|---|---|---|---|
| «Riaggancia» | sempre (comandabile) | `ui_cti_hangup(tenant, call_id)` | `hangup` |
| «Attesa» | `Talking` | `ui_cti_hold(tenant, call_id)` | `hold` |
| «Riprendi» | `Held` e `held_by_me` | `ui_cti_resume(tenant, call_id)` | `resume` |
| «Trasferisci» | `Talking` o `Held` | `ui_cti_transfer(tenant, call_id, to, mode)` | `transfer` |
| «Completa trasferimento» | `Consulting` aperta dal proprio interno | `ui_cti_transfer_complete(tenant, call_id)` | `complete` |
| «Annulla trasferimento» | come sopra | `ui_cti_transfer_cancel(tenant, call_id)` | `cancel` |

Tutte con `CallScope::Only(<interno della sessione>)` e `extension: None`: il servizio usa sempre il
proprio interno (nota del Task 8 del pezzo 5). «Riaggancia» agisce con un clic, senza conferma,
come il tasto del telefono **[scelta nostra]** (Ruling 18).

### 12.2 Trasferimento

`Dialog` «Trasferisci la chiamata»: `Field` + `Input` «Trasferisci a» (numero o interno, pulito con
`dialable`), `RadioButton` fra **«Subito»** (`blind`, predefinito) e **«Dopo aver parlato»**
(`attended`), `Button` «Trasferisci». Con «Dopo aver parlato» la riga passa a «In consultazione» e
mostra «Completa trasferimento» e «Annulla trasferimento».

### 12.3 Regole di ambito

- `call_id` viene dal browser ma vale solo se la chiamata è del proprio interno: altrimenti il
  servizio risponde 404 (`hangup`) o il rifiuto del pezzo 5; la pagina mostra «La chiamata è già
  terminata.» per 404 e `not_a_party` (non dice se la chiamata esiste) **[scelta nostra]**.
- `call_id` malformato (non `^[0-9A-Za-z._-]{1,64}$`): stesso testo, nessuna chiamata al servizio.
- Il controllo vale per ogni utente con `WebCti: Scrittura`, con o senza `CallControl` (§7).

## 13. Storico personale

### 13.1 Filtro nuovo

`CdrFilter` impara **`extension: Option<String>`**: se c'è, `build_query` aggiunge
`search_extensions: <interno>` in `$and` con gli altri filtri (indice esistente
`search_extensions_1_started_at_-1`). `search_extensions` comprende gli interni fatti squillare,
quindi lo storico mostra anche le chiamate di gruppo e coda perse dall'interno.

### 13.2 Dal momento del legame

Campo nuovo **`user_linked_at`** (`DateTime`, facoltativo, `serde(default)`) nel documento
dell'interno: `set_user_link` lo scrive quando lega un utente e lo toglie quando slega. Lo storico
della Web CTI aggiunge `from = max(filtro del periodo, user_linked_at)` quando c'è (Ruling 10): chi
riceve un interno usato prima da un collega non ne vede le chiamate. I legami esistenti non hanno il
campo e mostrano tutto lo storico dell'interno (detto nel README). Nessuna migrazione: il campo
nasce al primo legame dopo l'aggiornamento; la v1 non lo espone.

### 13.3 Server function

`ui_cti_history(tenant, period, direction, outcome, search, after)`:
- `period`: `7d` (predefinito), `30d`, `90d`, `all`; `from` = adesso meno il periodo;
- `direction`: `""`, `inbound`, `outbound`, `internal` (come la pagina «Registro chiamate»);
- `outcome`: `""` o un `OutcomeKind` (etichette di `ui_cdr::OUTCOMES`);
- `search`: testo cercato fra i numeri e gli interni (`number`, `numbers_allowed = true`), al più
  40 caratteri;
- `after`: cursore opaco di `search_page`, `limit` **25**;
- risposta: righe `CtiHistoryRow { id, started_at, direction_for_me: In | Out, other: CtiParty,
  outcome, talk_s, dialable: Option<String> }` e `next: Option<String>`.
Valori sconosciuti dei filtri o cursore illeggibile → testo §19 «Filtro non valido.», nessuna
lettura.

### 13.4 Nella pagina

Riga di filtri: tre `Select` (Periodo: «Ultimi 7 giorni», «Ultimi 30 giorni», «Ultimi 90 giorni»,
«Tutto»; Direzione: «Tutte», «In entrata», «In uscita», «Interne»; Esito: «Tutti gli esiti» più le
etichette di oggi) e `Input` «Cerca un numero». `Table`: Quando («oggi 10:42», «ieri 18:03», poi
data e ora), Verso («Ricevuta» o «Fatta», rispetto al proprio interno), Con (nome e numero), Esito
(`Badge`; «Senza risposta» in evidenza), Durata; azione **«Richiama»** (`Button`) quando
`dialable` c'è. **«Carica altri»** (`Button`) finché `next` c'è; al cambio di un filtro l'elenco
riparte. Stati vuoti: «Nessuna chiamata nel periodo.» e «Nessuna chiamata corrisponde ai filtri.»

## 14. Segreteria

### 14.1 Server function

- `ui_cti_voicemail(tenant)` → `CtiVoicemailView { enabled: bool, messages:
  Vec<CtiMessageRow { id, new: bool, caller: Option<CtiParty>, received_at, duration_s, dialable } > }`
  da `voicemail::messages(…, n, true)` (prima i nuovi). Casella assente o spenta: `enabled: false`,
  nessun errore.
- `ui_cti_voicemail_mark(tenant, id, read: bool)`: `locate` poi `move_message` verso `Old`
  (`read: true`) o `Inbox` (`false`).
- `ui_cti_voicemail_delete(tenant, id)`: `locate` poi `delete_message`.
- `id` malformato (non `^[0-9A-Za-z._-]{1,64}$`) o assente dalla propria casella: testo «Il
  messaggio non c'è più.» `Modified`: «Il messaggio è cambiato nel frattempo: l'elenco è stato
  aggiornato.» e la pagina rilegge.

### 14.2 Ascolto: rotta interna

**`GET /{tenant}/cti/voicemail/{id}/audio`**, `PanelRoute` («audio dei propri messaggi vocali per
il lettore della Web CTI, solo con la sessione»), nello stesso `cti_routes.rs` (Ruling 12):
1. tenant, Bearer, origine, sessione e `WebCti: Scrittura` come §10.2 (punti 1-5), con
   `cross_site_headers` anche sul `GET` (un `<audio>` di un altro sito non legge la segreteria);
2. casella = **proprio interno** dalla sessione; senza interno 404;
3. `id` validato come §14.1, poi `locate` sulla propria casella: assente → 404 (mai 403: non si
   rivela se l'id esiste in un'altra casella);
4. `voicemail::audio(…, AudioUse::Listen)`: scrive l'audit `voicemail.listen` con l'utente come
   oggi; `Modified` → 409;
5. risposta 200 con `Content-Type` del file, `Cache-Control: no-store`,
   `X-Content-Type-Options: nosniff`, `Content-Disposition: inline`; nessun `Range` (il file è
   piccolo e si legge intero, come la rotta di oggi).

Nessun `PersonalData: Lettura` richiesto: la casella è dell'utente (Ruling 6). La rotta di oggi
della pagina «Segreteria» del tenant non cambia.

### 14.3 Nella pagina

`Table`: Stato (`Badge` «Nuovo» per `new`), Da (nome e numero; «Numero nascosto» senza chiamante),
Ricevuto, Durata, Azioni: `ListenButton` (il lettore di `pages::sounds`, senza controlli nativi)
sull'indirizzo della rotta §14.2; **all'avvio** dell'ascolto di un messaggio nuovo la pagina chiama
`ui_cti_voicemail_mark(id, true)` (proprietà nuova facoltativa `on_start: Option<Callback<()>>` di
`ListenButton`; gli usi di oggi non cambiano) **[scelta nostra]**; `DropdownMenu` con «Segna come
nuovo» / «Segna come ascoltato», «Richiama» (se `dialable`) e «Cancella» con `AlertDialog`
«Cancellare il messaggio? Non si potrà recuperare.» (bottoni «Annulla» e «Cancella»). Notifiche:
«Messaggio cancellato.» Stati: `enabled: false` → `Empty` «La segreteria del tuo interno non è
attiva.» con «La attiva l'amministratore nella pagina dell'interno.»; nessun messaggio → `Empty`
«Nessun messaggio in segreteria.» La scheda rilegge l'elenco all'apertura, dopo ogni azione e a
ogni avviso `calls` che chiude una chiamata (un messaggio nuovo arriva a fine chiamata); il numero
dei nuovi nell'etichetta viene da `voicemail_new` della panoramica.

## 15. Token personali

Decisione della nota §32 del pezzo 10: **sì** (Ruling 11). Con un token personale il cui livello
effettivo (§7.2 del pezzo 10) dà `WebCti: Scrittura`:
- le **9** rotte dei comandi di `api_v1/calls.rs` (click-to-call, elenco, dettaglio, riaggancio,
  attesa, ripresa, trasferimento, completamento, annullamento) e `PATCH /api/v1/presence/{extension}`
  passano anche **senza** `CallControl`/`Presence`, sempre con `Only` sul proprio interno (stessa
  semantica di oggi: `extension_not_allowed`, 404 per l'interno o la chiamata di un altro,
  `extension_required` senza interno);
- `GET /api/v1/presence` e `GET /api/v1/presence/{extension}` **no**: leggere la presenza dei
  colleghi resta di `Presence: Elenco`/`Lettura`;
- WebSocket v1, chiamate attive, storico e ogni altra rotta: invariati.

Meccanica:
- `call_control::scope_of(caller, needed)` e `presence::scope_of(caller, needed, write = true)`:
  per `V1Caller::Personal`, se `permits(CallControl|Presence, needed)` è falso ma
  `permits(WebCti, Scrittura)` è vero → `Only(<interno>)` (o `ExtensionRequired`); altrimenti come
  oggi. Sessione e applicazione **invariate** (una sessione con solo `WebCti` sulla v1 riceve 403:
  la sessione usa la pagina, Ruling 11).
- Guardia di rotta nuova `v1_permission_or_own_extension(module, level)` per quelle 10 rotte: passa
  se `caller.permits(module, level)` **oppure** se il chiamante è `Personal` con `WebCti:
  Scrittura`; altrimenti 403 `forbidden`. La `PermissionDeclaration` resta quella di oggi; un
  elemento d'inventario nuovo **`OwnExtensionRoute { route, reason }`** (`yggdrasil_acl::permission`)
  dichiara l'alternativa, e un test fissa l'insieme esatto delle 10 rotte.
- OpenAPI: la descrizione delle 10 rotte aggiunge «Con un token personale basta anche `WebCti:
  Scrittura`, solo sul proprio interno.»; il tag `personal-tokens` ripete la regola.
- Nota datata nella spec del pezzo 10 (§32) alla chiusura di questo pezzo (§25).

## 16. Punto d'aggancio per il WebRTC (pezzo 12)

Nessun codice del pezzo 12 qui. Restano pronti:
- la pagina è fatta di sezioni-componente (`MyExtensionCard`, `PresenceCard`, `CallsCard`,
  `ContactsTab`, `HistoryTab`, `VoicemailTab`): il pezzo 12 aggiunge una `Card` «Telefono nel
  browser» nella prima riga e un bottone «Rispondi» sulle righe `Ringing` in arrivo;
- `CtiCall.state` distingue già `Ringing` e la direzione rispetto all'interno;
- il click-to-call resta «squilla prima il proprio interno»: un dispositivo WebRTC registrato sullo
  stesso interno squillerà insieme al telefono fisico senza cambiare `ui_cti_dial`;
- le rotte interne della Web CTI stanno sotto `/{tenant}/cti/…`, accanto a cui il pezzo 12 metterà
  la sua configurazione; il SIP su WebSocket sicuro **non** passa da `/{tenant}/cti/events`.

*Nota del 2026-12-14 (pezzo 12a, punto d'aggancio usato):* la rotta del SIP è
`GET /{tenant}/cti/sip`, in `cti_routes::router` accanto a `/{tenant}/cti/events`, con gli stessi
controlli di apertura; la riga «Telefono» di `MyExtensionCard` legge `CtiStateView.devices.phone`
(`CtiDevicesView { phone, browser }`) invece di `registered`, che vale ora `phone || browser`. Il
bottone «Rispondi», la `Card` «Telefono nel browser» e `ui_webrtc_config` sono di 12b.

## 17. Server function

Tutte in `crates/yggdrasil-server/src/ui_cti.rs` (backend) e dichiarate in `yggdrasil-ui::server::cti`
(firme), con `UiServerFn { access: UiAccess::Tenant(WEB_CTI_SCRITTURA), operation: "ui.cti.<azione>",
probe_body }` in `UI_SERVER_FNS`; l'utente e l'interno vengono dalla sessione (aiuto nuovo
`ui_auth::require_web_cti(tenant) -> (AppState, TenantContext, TenantPrincipal, Option<OwnExtension>)`).

| # | Funzione | Argomenti | Operazione |
|---|---|---|---|
| 1 | `ui_cti_overview` | `tenant` | `ui.cti.overview` |
| 2 | `ui_cti_set_dnd` | `tenant, dnd: bool` | `ui.cti.set_dnd` |
| 3 | `ui_cti_set_status` | `tenant, status: String` | `ui.cti.set_status` |
| 4 | `ui_cti_dial` | `tenant, to: String` | `ui.cti.dial` |
| 5 | `ui_cti_hangup` | `tenant, call_id` | `ui.cti.hangup` |
| 6 | `ui_cti_hold` | `tenant, call_id` | `ui.cti.hold` |
| 7 | `ui_cti_resume` | `tenant, call_id` | `ui.cti.resume` |
| 8 | `ui_cti_transfer` | `tenant, call_id, to, mode: String` (`blind`/`attended`) | `ui.cti.transfer` |
| 9 | `ui_cti_transfer_complete` | `tenant, call_id` | `ui.cti.transfer_complete` |
| 10 | `ui_cti_transfer_cancel` | `tenant, call_id` | `ui.cti.transfer_cancel` |
| 11 | `ui_cti_contacts` | `tenant, source: String` (`shared`/`personal`), `search, after` | `ui.cti.contacts` |
| 12 | `ui_cti_history` | `tenant, period, direction, outcome, search, after` | `ui.cti.history` |
| 13 | `ui_cti_voicemail` | `tenant` | `ui.cti.voicemail` |
| 14 | `ui_cti_voicemail_mark` | `tenant, id, read: bool` | `ui.cti.voicemail_mark` |
| 15 | `ui_cti_voicemail_delete` | `tenant, id` | `ui.cti.voicemail_delete` |

- La rubrica (`source=shared`) si legge con `WebCti: Scrittura` senza `Contacts` (Ruling 14);
  i personali sono sempre quelli dell'utente della sessione.
- Le scritture (2-10, 14, 15) passano dal controllo d'origine delle server function di oggi (POST,
  `cross_site_headers`).

## 18. Audit

Nessuna azione nuova (Ruling 15): click-to-call e comandi scrivono le voci del pezzo 5, presenza
`presence.dnd` e `presence.status` con origine `panel`, ascolto `voicemail.listen`, sempre con
l'attore della sessione come le altre pagine. Segna letto e cancella un proprio messaggio non
scrivono voci, come oggi nella pagina «Segreteria». Nessuna voce per letture, aperture e chiusure
del WebSocket.

## 19. Testi degli errori (elenco chiuso)

In `yggdrasil-ui/src/cti.rs`, mappati dal backend (`ManageError` con codice e testo nostro); ogni
altro errore del servizio diventa `SERVICE_UNAVAILABLE` e il dettaglio va nel log:

| Caso | Testo |
|---|---|
| nessun interno legato (`extension_required`) | «Nessun interno collegato al tuo utente.» |
| numero non componibile (422 `to`) | «Numero non valido: usa cifre, «*» e «#» (al più 32), con un «+» iniziale se serve.» |
| interno che non può avviare la chiamata (422 `extension`) | «Il tuo interno non può avviare chiamate dal centralino: chiedi all'amministratore.» |
| `click_to_call_pending` | «C'è già una chiamata in partenza dal tuo interno: rispondi al telefono o attendi.» |
| `too_many_pending` | «Troppe chiamate in partenza nel centralino: riprova fra poco.» |
| chiamata assente, di altri, `not_a_party`, id malformato | «La chiamata è già terminata.» |
| `call_not_controllable` | «Questa chiamata non passa dal centralino: si comanda solo dal telefono.» |
| trasferimento senza destinazione valida (422) | «Numero di trasferimento non valido.» |
| centralino irraggiungibile (503) | «Il centralino non risponde: riprova fra poco.» |
| stato manuale sconosciuto | «Stato non valido.» |
| filtro o cursore non validi | «Filtro non valido.» |
| messaggio assente | «Il messaggio non c'è più.» |
| `Modified` | «Il messaggio è cambiato nel frattempo: l'elenco è stato aggiornato.» |
| permesso perso | «Non hai più accesso alla Web CTI.» |

## 20. TUI

Nessuna schermata (Ruling 16). La TUI è la console di chi amministra il server e ha già presenza,
chiamate attive e segreteria del tenant; la Web CTI è la pagina di chi sta alla scrivania. La
navigazione della TUI (`tenant_nav`) non cambia; il modulo `WebCti` compare nell'editor dei ruoli
della TUI da `Module::ALL` come ogni modulo.

## 21. Sicurezza

- **Origine e CSRF**: server function come oggi (POST, controllo d'origine); le due rotte interne
  rifiutano `cross_site_headers` anche sul `GET` e sull'upgrade (§10.2, §14.2); il cookie di
  sessione resta quello di oggi.
- **Solo la sessione**: un Bearer (applicazione o personale) sulle rotte interne e sulle server
  function è 401 (inventario `PanelRoute` di oggi).
- **Tenant**: il tenant del percorso o dell'argomento deve essere quello della sessione (guardie di
  oggi); il bus si filtra per slug prima di ogni altro controllo.
- **Nessun dato di altri utenti**: interno, casella e contatti personali dalla sessione; id di
  chiamate e messaggi validati e cercati solo nel proprio ambito, 404 uniforme; avvisi del WebSocket
  senza dati.
- **Log**: id di connessione, slug, `user_id`, codici; mai numeri, nomi, id dei messaggi.
- **Limiti**: 5 WebSocket per utente; i limiti del click-to-call del pezzo 5; nessun limite nuovo
  sulle server function (come le altre pagine).

## 22. Componenti

- `yggdrasil_acl`: `Module::WebCti` (etichetta, descrizione), `grantable_to_applications` e
  `grantable_to_personal_tokens`, seed 14, `OwnExtensionRoute`.
- `yggdrasil_telephony`: `CdrFilter.extension`, `Extension.user_linked_at`, `build_query`.
- `services::extensions::set_user_link`: scrive e toglie `user_linked_at`.
- `services::cti` (nuovo): `own_extension`, `overview`, `own_calls`, `history`,
  `voicemail_view`, `dialable`, `topic_of`, `valid_id`.
- `services::call_control`: `in_snapshot` `pub(crate)`; `scope_of` con `WebCti` per `Personal`.
- `services::presence::scope_of`: idem per la scrittura.
- `api_v1/extract.rs`: `v1_permission_or_own_extension`; `api_v1/calls.rs` e `presence.rs`
  (`PATCH`) la usano.
- `cti_routes.rs` (nuovo): le due rotte interne; montato in `app.rs`/`serve.rs` accanto a
  `panel_files::router`.
- `ui_cti.rs` (nuovo): le 15 server function; `ui_auth.rs`: `require_web_cti`, `WEB_CTI_SCRITTURA`,
  voci in `UI_PAGES` e `UI_SERVER_FNS`; `login.rs`: `landing_path`.
- `yggdrasil-ui`: `cti.rs` (testi), `server/cti.rs` (tipi e firme), `pages/cti.rs` (pagina e client
  WebSocket), `layout.rs` (voce e icona), `server/manage.rs` (`Permissions.web_cti`),
  `pages/sounds.rs` (`ListenButton::on_start`), `app.rs` (rotta), `Cargo.toml` (feature di
  `web-sys`).

## 23. Test Rust

Nessun test da convertire. Nuovi o estesi:
- **unitari**: `dialable` (spazi, trattini, parentesi, `+`, `*#`, 33 cifre, lettere); `topic_of`
  per ogni tipo (chiamata propria come chi chiama, chiamato, chi risponde; `held_by`; `call.ended`
  di una chiamata già avvisata e di una mai vista; `extension.state` e `presence.changed` propri e
  altrui); `valid_id`; seed 14 (`up` idempotente, `down`); `Module::ALL` a 24;
  `grantable_to_*`; `scope_of` delle chiamate e della presenza per `Personal` con solo `WebCti`,
  con `WebCti` sotto `Scrittura`, per `Session` e `Application` con solo `WebCti` (invariati);
  filtro `extension` in `build_query`;
- **`cti_service.rs`** (MongoDB del pool): panoramica con e senza interno; storico solo
  dell'interno, dal `user_linked_at`, filtri e cursore (26 record → 25 + `next`); `set_user_link`
  che scrive e toglie `user_linked_at`; segreteria: elenco, segna letto/nuovo, cancella, id di
  un'altra casella → assente, `Modified`;
- **`ui_cti.rs`** (server function): le 15 voci nella sonda `ui_server_fn_access` (senza cookie,
  utente senza `WebCti`); ogni funzione con un utente senza interno → `extension_required`
  (salvo `overview` → `extension: None`); `ui_cti_hangup` con l'id di una chiamata fra altri
  interni → «La chiamata è già terminata.»; contatti personali di un altro mai restituiti;
  `ui_cti_set_dnd` con origine `panel` e `Only`;
- **rotte interne** (`cti_routes.rs`): apertura del WebSocket 401 senza cookie, 401 con Bearer,
  403 con `Origin` estraneo, 403 senza `WebCti`, 404 tenant sconosciuto, 429 alla sesta
  connessione; `hello`, `changed` sul cambio della propria presenza, nessun messaggio per la
  presenza di un altro interno, `resync` su `Lagged`, chiusura 4401 al logout e 4403 al ruolo
  tolto (con `credentials_changed`), 1008 su un messaggio del client; audio 200 con le
  intestazioni, 404 per l'id di un'altra casella, 403 cross-site, audit `voicemail.listen`;
- **`api_v1_call_commands.rs`** e **`api_v1_presence.rs`**: token personale con solo `WebCti:
  Scrittura` → click-to-call 202 sul proprio interno, `extension_not_allowed`, elenco filtrato,
  `PATCH` proprio 200 e altrui 404, `GET /api/v1/presence` 403; sessione con solo `WebCti` → 403;
  inventario `OwnExtensionRoute` = esattamente le 10 rotte;
- **pannello**: `ui_routes_declared` e i conteggi di `UI_PAGES`/`UI_SERVER_FNS`; `tenant_nav_groups`
  con e senza `WebCti`; `landing_path` nei tre casi; conversione delle viste.

Regole: quelle del §22 della spec di 7a; test con `packaging/dev/test.sh` e filtro, nextest, pool
MongoDB, mai in background né in parallelo fra agenti.

## 24. Prova end-to-end: sezione f4m

Su debian-12 e alpine-3.22, in `packaging/test/in-container-test.sh` (lanciata da
`packaging/install-test.sh`), dopo la `f4l` e prima della 17, con `[f4m]=16c` in `e2e_select`
(e `f4m` fra i nomi noti e nell'elenco in testa allo script). Dati con il prefisso `f4m` (ruoli,
utenti, contatti, file `/root/f4m-*`, variabili `f4m_`); interni e porte dei telefoni `vmphone.py`
liberi verificati dal Task 1 con grep (proposta: tre interni A, B, C con telefono, come la f4e e la
f4l). Server function chiamate con `curl` come la f4l (`ui_request`, POST form con cookie e
`Origin`); client WebSocket `/root/f4c-ws.py` con un file d'intestazioni con `Cookie` e `Origin`
(se oggi manda solo `Authorization`, il Task lo estende senza cambiare la f4c).

1. **Preparazione**: ruolo `f4m-scrivania` con solo `WebCti: Scrittura`; ruolo `f4m-chiave` con
   `WebCti` e `PersonalTokens: Scrittura`; utenti `f4m-mario` (legato ad A), `f4m-anna` (legata a
   B), `f4m-luca` (con `f4m-scrivania`, senza interno), `f4m-nessuno` (ruolo con solo `Contacts:
   Elenco`); login con il cambio della password iniziale.
2. **Permesso**: `GET /api/v1/permissions/modules` ha `WebCti` con `grantable_to_applications`
   falso e `grantable_to_personal_tokens` vero; il ruolo `tenant-admin` ha `WebCti: Scrittura`
   (seed 14); un'applicazione con `WebCti` → 422.
3. **Pagina**: `GET /{t}/admin/me/phone` con mario → 200 col titolo «Il mio telefono»; con
   `f4m-nessuno` → la risposta delle pagine senza permesso; login di mario → atterraggio su
   `/admin/me/phone`.
4. **Panoramica**: `ui_cti_overview` (mario) → interno A, registrato, `idle`, `dnd` falso.
5. **Presenza**: `ui_cti_set_dnd(true)` → panoramica e `GET /api/v1/presence/A` (amministratore)
   con `dnd` vero e origine `panel`; `ui_cti_set_status("meeting")` → `meeting`; `"vacanza"` →
   «Stato non valido.»; DND spento.
6. **Tempo reale**: WebSocket di mario → `hello` con A; un cambio della presenza di A → `changed`
   con `presence` entro 5 s; WebSocket di anna aperto insieme → **nessun** messaggio per il cambio
   di A, `changed` per un cambio di B; apertura senza cookie → 401, con `Origin:
   https://evil.example` → 403, con il Bearer di un token → 401; sesta connessione di mario → 429;
   nessuna cifra del numero di B nei messaggi ricevuti da mario.
7. **Click-to-call**: `ui_cti_dial("B")` → A squilla e risponde, poi B; panoramica con una chiamata
   `talking` verso B; `ui_cti_hold` → `held`, `ui_cti_resume` → `talking`; `ui_cti_transfer(…,
   "C", "blind")` → la chiamata passa fra B e C e sparisce dalla panoramica di mario; WebSocket di
   mario con `changed` `calls` a ogni passo; `ui_cti_dial("12ab")` → «Numero non valido…».
8. **Ambito**: con la chiamata B-C ancora aperta, `ui_cti_hangup` di mario con il suo id → «La
   chiamata è già terminata.» e la chiamata resta; la panoramica di anna la mostra; riaggancio da
   anna → chiusa.
9. **Contatti**: un contatto `f4m-fornitore` nella rubrica (amministratore) e un contatto personale
   di mario; `ui_cti_contacts(shared, "f4m")` (mario, senza `Contacts`) lo trova;
   `ui_cti_contacts(personal)` di mario ha il suo, quello di anna no.
10. **Storico**: `ui_cti_history` di mario ha le chiamate del caso 7 con l'altra parte in chiaro
    (mario non ha `PersonalData`); quello di luca (senza interno) → «Nessun interno collegato al tuo
    utente.»; una chiamata fra B e C (caso 8) è nello storico di anna e non in quello di mario;
    l'amministratore slega e rilega A a mario → lo storico di mario riparte vuoto
    (`user_linked_at`); `period=boh` → «Filtro non valido.»
11. **Segreteria**: un messaggio lasciato nella casella di A (come la f4h); `ui_cti_voicemail` → 1
    nuovo con il chiamante; `GET /{t}/cti/voicemail/{id}/audio` (mario) → 200, `Cache-Control:
    no-store`, voce `voicemail.listen`; con `Origin` estraneo → 403; lo stesso id con la sessione di
    anna → 404; `ui_cti_voicemail_mark(id, true)` → non più nuovo; `ui_cti_voicemail_delete` →
    elenco vuoto.
12. **Senza interno**: luca → panoramica con `extension: null`, `ui_cti_dial` → «Nessun interno
    collegato al tuo utente.», WebSocket `hello` con `null`; l'amministratore lega C a luca → `hello`
    con C entro 35 s; legame tolto.
13. **Token personali**: mario con `f4m-chiave` crea un token con `grants` `WebCti: Scrittura`;
    `POST /api/v1/calls` senza `extension` → 202 (chiamata chiusa subito), con `extension` = B →
    403 `extension_not_allowed`; `PATCH /api/v1/presence/A` → 200, `…/B` → 404; `GET
    /api/v1/presence` → 403; la stessa `POST /api/v1/calls` con la **sessione** di mario → 403.
14. **Permesso tolto**: l'amministratore toglie `WebCti` a `f4m-chiave`/`f4m-scrivania` → il
    WebSocket di mario chiude con 4403 entro 5 s, `ui_cti_overview` → 403, il token → 403 su `POST
    /api/v1/calls`; ruolo ripristinato.
15. **Sessione chiusa**: logout di mario → il suo WebSocket chiude con 4401 entro 35 s.
16. **Audit e riservatezza**: voci dei comandi e `presence.dnd` con l'attore di mario,
    `voicemail.listen`; nessun numero di B o C nel log del servizio per le connessioni della f4m.
17. **Pulizia** in ordine inverso, ognuna col suo `check`: messaggi, contatti, token, legami,
    utenti, ruoli, telefoni fermati; `umask 077` a inizio sezione; in caso di `FALLITO` una
    funzione `f4m_restore` riporta almeno i legami degli interni e toglie `/root/f4m-*` (lezioni
    T8-2 e T8-3 della f4l).

## 25. Documenti

README (sezione «Web CTI» dopo «Token personali»: chi entra, permesso `WebCti` e ruolo consigliato
«Scrivania», proprio interno, cosa si vede, numeri in chiaro sulle proprie chiamate, storico dal
legame, segreteria, token personali con `WebCti`, cosa manca fino al pezzo 12), `packaging/README`
(`f4m`), JOURNAL, STATE (prossima azione: pezzo 12), roadmap (Fase 4: pezzo 11 chiuso),
scomposizione (nota datata alla chiusura), **spec del pezzo 10** (nota datata nel §32: «deciso nel
pezzo 11: `WebCti: Scrittura` apre `scope_of` di comandi e scrittura della presenza ai token
personali sul proprio interno»).

## 26. Prova visiva

Con la demo locale (`run-demo.sh`, 127.0.0.1:8090) se il target `wasm32-unknown-unknown` è
installato: pagina «Il mio telefono» in chiaro e in scuro, con interno, senza interno, con una
chiamata in corso (o la tabella vuota), dialogo «Trasferisci la chiamata», le tre schede, l'`Alert`
di riconnessione (fermando il server). La demo non si modifica: se servono dati, solo dal
pannello. Senza il target la prova resta all'utente con questo elenco, scritto nel JOURNAL e in
STATE come nei pezzi 9 e 10.

## 27. Lasciato a chi costruisce

Disposizione interna dei moduli, nomi delle strutture non fissati qui, scelta fra `Tabs` interne e
`Select` per la fonte dei contatti, icone, formato esatto delle date relative, posizione del
contatore del bus per le connessioni della Web CTI, nomi dei test non elencati, come il client
WebSocket ferma i timer alla chiusura della pagina (purché non restino connessioni aperte).

## 28. Rischi

- **Client WebSocket nel WASM**: primo uso di `web_sys::WebSocket` nel pannello; chiusure e timer
  che sopravvivono alla navigazione lasciano connessioni aperte. Mitigazione: test della chiusura
  col cambio di pagina nella prova visiva e il limite di 5 connessioni per utente.
- **Costo per avviso**: ogni `changed` fa una `ui_cti_overview` (istantanea in memoria, una lettura
  della presenza, un elenco della cartella della segreteria). Con pochi eventi per interno è
  trascurabile; se la cartella della segreteria fosse lenta, `voicemail_new` passa a un conteggio
  in cache (backlog).
- **Filtro degli eventi per connessione**: ogni connessione analizza la busta `full` di ogni evento
  del tenant (al più qualche centinaio di connessioni per tenant): accettato; misurabile con la f4m.
- **Guardia nuova sulle 10 rotte**: un errore aprirebbe i comandi a tutti gli interni per un token
  con `WebCti`; il servizio resta `Only` per `Personal` comunque (difesa doppia) e i test lo
  provano.
- **`user_linked_at` assente** sui legami esistenti: storico completo per chi è già legato (detto
  nel README).

## 29. Approcci considerati

### 29.1 Tempo reale

| | Cosa | Contro |
|---|---|---|
| A | WebSocket v1 `/api/v1/events` con la sessione nel browser | chiede `ActiveCalls`/`Extensions`/`Presence` e porta gli eventi di tutto il tenant al browser: dati di altri |
| **B** | rotta interna con la sessione, filtro sul proprio interno, solo avvisi | un endpoint in più; un giro di server function per avviso |
| C | solo polling ogni 2 s | carico costante, ritardo visibile su squillo e attesa |

Scelta: **B**.

### 29.2 Ascolto della segreteria

| | Cosa | Contro |
|---|---|---|
| A | la rotta interna di oggi con casella e indice nel percorso | chiede `Voicemail` e `PersonalData`; la casella viene dal browser |
| **B** | rotta nuova per id, casella dalla sessione | una rotta in più |

Scelta: **B**.

### 29.3 Token personali e `WebCti`

| | Cosa | Contro |
|---|---|---|
| **A** | `WebCti: Scrittura` apre comandi e scrittura della presenza sul proprio interno | una guardia alternativa su 10 rotte |
| B | nulla: il token resta a `CallControl` | per il click-to-call dal CRM bisogna dare `CallControl`, che con la sessione apre tutti gli interni |

Scelta: **A**.

### 29.4 Dividere il pezzo

| | Cosa | Contro |
|---|---|---|
| A | 11a (servizi, rotte, token) e 11b (pagina, f4m) | la pagina è il prodotto; due piani per 0 rotte v1 |
| **B** | un pezzo solo, 8 task | un piano lungo |

Scelta: **B**.

## 30. Conteggio finale

- Rotte v1 nuove: **0**. Rotte v1 che cambiano guardia: **10** (9 di `calls.rs`, `PATCH` della
  presenza), solo per i token personali.
- Rotte interne del pannello nuove: **2** (`GET /{tenant}/cti/events`, `GET
  /{tenant}/cti/voicemail/{id}/audio`).
- Pagine del pannello: **1**. Server function: **15**.
- Moduli RBAC: 24. Seed ACL **14**. Migrazioni utente: nessuna. Collezioni nuove: nessuna. Campi
  nuovi: `extensions.user_linked_at`, `CdrFilter.extension`.
- Task: 8.

## 31. Task del piano (indicativi)

1. **Contratti comuni**: `Module::WebCti`, seed 14, `grantable_*`, `OwnExtensionRoute`,
   `Permissions.web_cti`, testi di `yggdrasil-ui/src/cti.rs`, firme e tipi di `server/cti.rs`,
   voci di `UI_PAGES`/`UI_SERVER_FNS` e `PanelRoute` (corpi che rispondono «non disponibile»),
   valori liberi della f4m.
2. **Servizio**: `services::cti`, `CdrFilter.extension`, `user_linked_at` in `set_user_link`,
   `in_snapshot` `pub(crate)`, `cti_service.rs`. Dopo il Task 1.
3. **Server function** (`ui_cti.rs`, `require_web_cti`, `landing_path`) e loro test. Dopo il Task 2.
4. **Rotte interne** (`cti_routes.rs`: WebSocket e audio) e loro test. Dopo il Task 2, in parallelo
   al 3 (nessun testcontainer in parallelo).
5. **Token personali**: `scope_of`, `v1_permission_or_own_extension`, `calls.rs`, `presence.rs`,
   OpenAPI, test. Dopo il Task 1.
6. **Pagina** (`pages/cti.rs`, client WebSocket, `ListenButton::on_start`, navigazione, feature di
   `web-sys`). Dopo i Task 3 e 4; worktree.
7. **Sezione f4m**.
8. **Giri completi** su debian-12 e alpine-3.22, suite della workspace, prova visiva (§26),
   documenti (§25).

Regole delle memorie del progetto: test solo con `packaging/dev/test.sh` e filtro, `--all` solo a
fine pezzo, mai `cargo test` in background o in parallelo fra agenti, worktree con `target`
proprio, `cargo clean` fra i task oltre la soglia, caselle del piano spuntate a ogni task.

## 32. Review Focus

Input da provare e guasti probabili, per chi rivede i task:
- **Interno dal browser**: cercare ogni argomento `extension`/`number` nelle 15 server function e
  nelle due rotte: non deve esisterne uno che arrivi a un servizio.
- **Id di chiamate e messaggi** di altri interni o tenant, malformati, lunghi 10 000 caratteri, con
  `../`: sempre il testo uniforme, mai un 403 che rivela l'esistenza, mai un percorso di file
  costruito dall'id senza `locate`.
- **`Only` sempre**: un amministratore con `CallControl: Scrittura` che usa la pagina non agisce su
  altri interni; `extension: None` passato ai servizi.
- **WebSocket**: avvisi per eventi di un altro tenant o di un altro interno; `call.ended` di una
  chiamata trasferita via che non arriva (pagina con una chiamata fantasma); timer e connessioni che
  restano dopo la navigazione; riconnessione a raffica senza attesa; 4401/4403 non gestiti;
  `Lagged` ignorato.
- **Origine**: upgrade e audio con `Origin` estraneo, senza `Origin` ma con `Sec-Fetch-Site:
  cross-site`, con un Bearer valido.
- **Guardia alternativa**: un token con `WebCti` sotto `Scrittura`, una sessione con solo `WebCti`,
  un'applicazione (non può avere `WebCti`), un token con `WebCti` e senza interno
  (`extension_required`), un token con `CallControl` e senza `WebCti` (invariato).
- **Storico**: `user_linked_at` ignorato o confrontato nel fuso sbagliato; filtro `extension`
  messo in `$or` invece che in `$and` (vedrebbe tutto il tenant cercando un numero); cursore di un
  altro filtro.
- **Numeri in chiaro**: che `numbers_visible = true` valga **solo** nelle funzioni della Web CTI e
  non trapeli nelle pagine del tenant.
- **Segreteria**: segnare letto un messaggio rinumerato (`Modified`), ascolto che non segna letto,
  `on_start` che parte anche per i messaggi già vecchi (inutile ma innocuo).
- **rust-ui**: nessun `<audio controls>`, `<select>`, `<input type=date>`, nessun bottone fatto a
  mano; testi solo dalle costanti.
- **Seed 14**: `down` che toglie `WebCti` anche dai ruoli personalizzati (voluto, come gli altri);
  ruoli di sistema nuovi senza la voce.

## 33. Criteri di accettazione

1. Un utente con solo `WebCti: Scrittura` e un interno legato entra con il login del pannello,
   atterra su «Il mio telefono» e vede stato, presenza e chiamate del proprio interno.
2. Attiva e spegne il non disturbare e cambia lo stato manuale; v1, telefono ed eventi vedono lo
   stesso stato con origine `panel`.
3. Chiama con un clic dalla composizione, dalla rubrica, dai propri contatti, dallo storico e da un
   messaggio; mette in attesa, riprende, trasferisce subito e dopo aver parlato, riaggancia.
4. La pagina si aggiorna da sola entro 2 s a ogni cambio del proprio interno, senza ricevere dati di
   altri interni; si riconnette dopo un'interruzione; chiude al logout e alla perdita del permesso.
5. Storico personale con filtri e «Carica altri», numeri in chiaro, solo dal legame.
6. Segreteria: elenco, ascolto senza controlli nativi che segna letto, segna nuovo, cancella; audio
   servito solo con la sessione, dalla stessa origine, solo della propria casella.
7. Nessuna azione e nessun dato su interni, caselle o contatti personali di altri, con qualunque
   input.
8. Un token personale con `WebCti: Scrittura` fa click-to-call, comandi e scrittura della presenza
   solo sul proprio interno; una sessione con solo `WebCti` resta 403 sulla v1.
9. Seed 14 applicato, `Module::ALL` a 24, inventari (`ui_routes_declared`, `PanelRoute`,
   `OwnExtensionRoute`, permessi v1, OpenAPI) verdi.
10. f4m verde su debian-12 e alpine-3.22; giri completi verdi; suite della workspace verde; `cargo
    fmt` e `clippy -D warnings` puliti; documenti di §25 aggiornati; prova visiva fatta o lasciata
    all'utente con l'elenco di §26.

## 34. Scelte prese in autonomia

1. Ruling: il pezzo 11 non si divide — 0 rotte v1, 2 rotte interne, 15 server function e 8 task
   stanno sotto le soglie; la pagina è il prodotto e va provata intera — costo: un piano lungo.
2. Ruling: modulo `WebCti` con il solo livello `Scrittura` significativo — la pagina è una sola e
   una Web CTI «in sola lettura» non ha un caso d'uso dichiarato; stesso schema di
   `PersonalTokens` — costo: tre livelli che valgono «nessuno»; una vista di sola lettura futura
   userebbe `Lettura` senza migrazioni.
3. Ruling: seed 14 a `tenant-admin` (`Scrittura`) e `privacy-admin` (`Nessuno`), nessun ruolo di
   sistema nuovo — come i moduli dei pezzi 5, 6 e 10; i ruoli personalizzati esistono dal pezzo 1
   — costo: su un'installazione pulita l'amministratore crea il ruolo «Scrivania» prima di dare la
   Web CTI ai colleghi (scritto nel README).
4. Ruling: pagina `/:tenant/admin/me/phone` «Il mio telefono» in cima al gruppo «Personale», e
   atterraggio lì per chi ha `WebCti` e non la dashboard — è la pagina di tutti i giorni di chi non
   amministra; il nome regge anche il softphone del pezzo 12 — costo: un ramo in più in
   `landing_path`.
5. Ruling: la pagina usa sempre `Only` sul proprio interno, anche per chi ha `CallControl` o
   `Presence` sul tenant — una pagina dal significato unico; il controllo degli altri interni è
   della console della Fase 7 — costo: l'amministratore non comanda gli altri dalla Web CTI.
6. Ruling: numeri e nomi delle proprie chiamate, del proprio storico e della propria segreteria in
   chiaro senza `PersonalData`, e ascolto della propria casella senza `PersonalData` — sono i dati
   che il telefono dell'utente già mostra e riproduce; `PersonalData` protegge i dati degli altri —
   costo: se un'azienda volesse nascondere ai dipendenti i numeri dei propri clienti, servirebbe
   un'impostazione del tenant (backlog).
7. Ruling: il WebSocket della Web CTI manda solo avvisi senza dati e la pagina rilegge lo stato con
   una server function — un solo percorso per i dati (quello delle server function, con le sue
   guardie), riconnessione banale, nessun dato di altri sul filo — costo: un giro in più per ogni
   cambio (decine di millisecondi).
8. Ruling: le chiamate servite dal ripiego `Dial()` del pezzo 4 compaiono senza azioni con «Non
   comandabile» — l'utente vede comunque che è al telefono — costo: un ramo di vista in più.
9. Ruling: «chiamata del proprio interno» = stessa regola di `CallScope::Only` (chi chiama, chi è
   chiamato, chi risponde, chi ha messo in attesa); le chiamate di gruppo e coda entrano alla
   risposta — visibile = comandabile, una regola sola — costo: prima della risposta a una chiamata
   di gruppo la pagina dice solo «Squilla», senza il chiamante (backlog: lo squillo per passo
   `ring` nell'istantanea).
10. Ruling: storico personale dal momento del legame (`extensions.user_linked_at`, scritto da
    `set_user_link`), completo per i legami precedenti all'aggiornamento — chi eredita un interno
    non legge le chiamate del collega — costo: un campo nuovo; storico completo sui legami già
    esistenti.
11. Ruling: `WebCti: Scrittura` apre ai **token personali** comandi e scrittura della presenza sul
    proprio interno anche senza `CallControl`/`Presence`, con una guardia alternativa dichiarata
    (`OwnExtensionRoute`) sulle 10 rotte; la sessione sulla v1 resta a `CallControl`/`Presence` —
    il click-to-call dal CRM personale non deve costare `CallControl` (che con la sessione apre
    tutti gli interni), e un token non fa mai più di quanto l'utente fa dalla pagina — costo: un
    tipo d'inventario e una guardia in più; una sessione con solo `WebCti` riceve 403 sulla v1.
12. Ruling: audio della segreteria da una rotta interna nuova per id, con la casella dalla sessione
    e il controllo d'origine anche sul `GET` — nessun interno dal browser, nessun `PersonalData`
    richiesto sulla propria casella — costo: una rotta interna in più accanto a quella del tenant.
13. Ruling: segreteria con ascolto, segna letto (anche automatico all'avvio dell'ascolto), segna
    nuovo e cancella; niente download, inoltro, saluti, PIN — è ciò che il tasto della segreteria
    del telefono fa; le copie dei file restano sul server — costo: chi vuole salvare un messaggio
    lo chiede all'amministratore (backlog).
14. Ruling: la rubrica aziendale si legge dalla Web CTI con `WebCti` senza `Contacts` — la stessa
    rubrica è già sui telefoni di tutti gli interni (directory del provisioning) e senza di essa il
    click-to-call dai contatti non esiste — costo: chi ha `WebCti` legge nomi e numeri della
    rubrica anche senza `Contacts: Elenco`.
15. Ruling: nessuna azione d'audit nuova; segna letto e cancella i propri messaggi non scrivono
    voci, come oggi — le azioni che toccano il centralino sono già registrate dai servizi; i
    messaggi sono dell'utente — costo: una cancellazione contestata non ha traccia nell'audit.
16. Ruling: nessuna schermata della TUI — la TUI è la console di chi amministra il server; la Web
    CTI è del browser alla scrivania e la regola «da API, pannello e TUI» vale per ciò che si
    configura — costo: nessuno per l'esercizio; la TUI non fa click-to-call per conto proprio.
17. Ruling: nessuna rotta v1 nuova («mio storico», «mia segreteria») — la Web CTI passa dalle
    server function (decisione 3) e i programmi hanno già storico e segreteria con i loro permessi
    — costo: un'integrazione personale che vuole solo il proprio storico deve avere `Cdr` (backlog
    se richiesto).
18. Ruling: «Riaggancia» senza conferma; trasferimento con «Subito» predefinito — come i tasti del
    telefono — costo: un clic sbagliato chiude la chiamata.
19. Ruling: al più 5 WebSocket della Web CTI per utente, polling ogni 10 s senza WebSocket e ogni 60
    s con — più schede sono normali, una raffica no; il polling copre bus e reti instabili — costo:
    una sesta scheda resta senza tempo reale.
20. Ruling: origine `panel` per i cambi di presenza della Web CTI, nessuna origine nuova — la Web CTI
    è una pagina del pannello; `PresenceSource` resta com'è nell'API e nel dialplan — costo: lo
    storico della presenza non distingue la Web CTI dalla scheda del tenant.
21. Ruling: nessuna ADR — nessuna dipendenza nuova (solo feature di `web-sys`), stesso bus, stessi
    servizi — costo: se il client WebSocket nel WASM si rivelasse fragile, il ripiego è il polling
    di §10.6, già previsto.

## 34. Note datate di chiusura (2026-12-14)

- **Ruling 14 adattato.** La rubrica aziendale si legge con `Contacts ≥ Elenco` **oppure** con la
  directory dei telefoni accesa (`enabled && shared`); altrimenti `available: false` con un testo
  nuovo («rubrica non pubblicata», fuori dal §19). La premessa «la rubrica è già sui telefoni di
  tutti» vale solo con la directory accesa, spenta per difetto. Su un tenant senza directory la
  scheda «Rubrica aziendale» resta vuota per chi ha solo `WebCti`.
- **Firma di `require_web_cti` (§17).** A 3 elementi, `(AppState, TenantContext, TenantPrincipal)`
  (Ruling P7); l'interno si legge con `services::cti::own_extension` in ogni funzione.
- **`user_linked_at` (§13.2, §22).** Scritto da `link_user` (non da `set_user_link` direttamente) e
  tolto da `link_user` e `purge_one`; fuori dalla struttura `Extension`, letto con una proiezione;
  non rinnovato da un `PUT` con lo stesso utente (Ruling P6).
- **Altri scostamenti accettati.** `ManageError` senza codici: `extension_required` è il testo del
  §19 (Ruling 4); tetto di 5 connessioni con `try_connect_limited` (Ruling 5, P17); `mode` del
  trasferimento fuori da `blind`/`attended` → «Filtro non valido.» (Ruling 6); `topic_of` con
  `known_call` in più e `CtiMessageView.received_at` in RFC 3339 (P17); `personal_web_cti_only_own`
  asserisce 409 `not_a_party` per le chiamate registrate di altri (P10).
- **Regola di parte estesa (§9.3, §10.4, §12.3).** Chi ha trasferito la chiamata non ne è più
  parte (`transferred_out`) e non la vede né la comanda (404 o `not_a_party` come per le chiamate
  altrui); chi l'ha ricevuta (`transferred_in`) lo è. Contano solo i passi `transfer` con esito
  `Success`. «L'altra parte» (`sides`) di chi è in linea è l'ultimo interno di `transferred_in`
  che non è lui, altrimenti il primo fra chiamante e chiamato che non è lui né chi ha trasferito.
  Nello storico, per chi ha ricevuto il trasferimento, «Con» resta chi ha trasferito (il CDR è
  unico). Postazioni condivise (numero della postazione nel `from`) e nome dell'interno entrato
  per trasferimento: backlog.
