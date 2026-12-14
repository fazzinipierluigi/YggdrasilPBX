# Token personali (Fase 4, pezzo 10) — spec

Data: 2026-12-13. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 10 — Token personali», le «Convenzioni della v1» e le «Regole comuni a tutti i pezzi».
Modello dei token, dell'ingresso Bearer, dei limiti e del rilevamento dei token sbagliati: spec
del pezzo 2 (`docs/superpowers/specs/2026-12-09-phase4-apps-tokens-design.md`, §6-§9, §13-§17),
ripresa senza ripeterla dove non cambia. Ambiti «solo il proprio interno» già pronti nei
servizi: spec del pezzo 5 (`…-call-commands-design.md`, §9.2, `CallScope::Only`) e del pezzo 6
(`…-presence-dnd-design.md`, §9.2, `PresenceScope::Only`). WebSocket degli eventi: spec del
pezzo 3 (`…-events-design.md`, §10). Forma delle rotte, mappatura degli errori e regole dei
corpi: spec di 7a (§6), 7b, 8a, 8b (§7) e 9 (§7), riprese senza ripeterle dove non cambiano.
Parte da `develop` dopo il merge del pezzo 9 (`6e209ec`) e i commit di questa spec e del suo
piano; branch `feat/phase4-personal-tokens`. Migrazione degli utenti **6** (`USER_MIGRATIONS`),
seed delle ACL **13**, un modulo RBAC nuovo, nessuna ADR. Sezione di prova nuova **f4l**.

Conteggio (§31): **7 rotte v1** nuove (tutte del tenant), nessuna rotta vecchia da togliere,
nessuna rotta interna del pannello, 8 task. Sotto le soglie (~25 rotte, ~10 task): **il pezzo 10
non si divide** (Ruling 1).

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta nostra]** e raccolte in fondo (§33) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Il pezzo 2 ha dato una chiave ai programmi del tenant (le applicazioni), ma non alle persone: chi
vuole far fare click-to-call al proprio CRM dal proprio interno, leggere i propri contatti
personali da uno script o seguire le proprie chiamate in un WebSocket deve chiedere
all'amministratore un'applicazione, che non agisce «come lui» e non legge i personali (Ruling
della scomposizione: «un'integrazione che li vuole usa un token personale»).

Alla fine del pezzo un utente, dal suo profilo (API con la sessione, pannello, TUI), crea un
**token personale** con una scadenza, eventualmente ridotto a un sottoinsieme dei propri
permessi, lo vede **una volta sola**, e lo usa come Bearer sulla v1 e sul WebSocket: il token
agisce **come l'utente**, mai oltre i suoi permessi **di quel momento**, e i comandi sulle
chiamate e la presenza li esercita **solo sul proprio interno**. L'amministratore vede i token
personali del tenant e li revoca; un utente disattivato o cancellato non entra più con i suoi
token.

Successo: Mario, interno 166, con un ruolo che gli dà `CallControl: Scrittura` e
`PersonalTokens: Scrittura`, crea dal pannello il token «CRM» a 90 giorni con
`CallControl: Scrittura` e `Contacts: Elenco`; il CRM, con quel token, fa partire una chiamata
dal 166 senza indicare l'interno, riceve 403 se prova a farla partire dal 167, cerca un numero in
rubrica e riceve 403 su tutto il resto; quando l'amministratore toglie a Mario il ruolo, il token
smette subito di fare click-to-call.

## 2. Obiettivi

1. **Token personali** (§8): appartengono a un utente del tenant, forma `yggp_<slug>_<id>_<segreto>`,
   nel DB solo l'hash, mostrati una volta, etichetta, **scadenza obbligatoria** entro 366 giorni,
   ultimo uso, revoca immediata.
2. **Permessi** (§7): un token ha i permessi effettivi dell'utente **al momento della richiesta**
   (ruoli assegnati, mai il breakglass), oppure un sottoinsieme fissato alla creazione, sempre
   ricalcolato come minimo fra le voci del token e i livelli correnti dell'utente; moduli che
   amministrano identità mai concessi; accesso ai dati personali (`/api/v1/me…`) come scelta del
   token.
3. **Proprio interno** (§10): con un token personale i comandi del pezzo 5 e le scritture della
   presenza del pezzo 6 valgono solo sull'interno legato all'utente.
4. **Chi può** (§6): modulo RBAC nuovo `PersonalTokens` («Token personali») per creare e usare
   i propri token; l'amministratore vede e revoca i token del tenant con `Users`.
5. **Ciclo di vita** (§9): utente disattivato → token sospesi; password reimpostata
   dall'amministratore → token revocati; utente cancellato → token cancellati; permesso
   `PersonalTokens` tolto → token sospesi; aggiornamento immediato delle connessioni WebSocket.
6. **Ingresso** (§11): lo stesso Bearer, lo stesso secchiello, lo stesso rilevamento dei token
   sbagliati del pezzo 2; codici specifici solo col segreto giusto.
7. **Rotte v1** (§12) con le convenzioni, `#[utoipa::path]`, `PermissionDeclaration` o
   `SelfRoute`, test 200/401/403, audit (§15).
8. **Pannello e TUI** (§19, §20): «I miei token» nel gruppo «Personale», «Token personali» nel
   gruppo «Utenti e ruoli»; solo componenti e blocchi rust-ui.
9. **Prova end-to-end f4l** (§24) su debian-12 e alpine-3.22.

## 3. Non obiettivi (questo pezzo)

- **Gestione di utenti, ruoli, applicazioni, webhook e token con un token personale**: restano
  della sola sessione (Ruling 6). L'integrazione HR che crea utenti, rimandata dal Ruling 2 del
  pezzo 2 «ai token personali o a una decisione futura», resta **backlog della Fase 11**.
- **Token che revoca se stesso** (`DELETE` del token corrente con il suo Bearer): backlog.
- **Token personali della piattaforma**: nessuno (decisione 5 della scomposizione).
- **Webhook personali**: i webhook restano delle applicazioni (pezzo 9).
- **Permesso «proprio interno» senza `CallControl`**: un utente senza `CallControl: Scrittura`
  non fa click-to-call nemmeno sul proprio interno con un token (Ruling 9); il permesso della
  Web CTI del pezzo 11 deciderà se aprirlo anche ai token personali (nota per la spec del pezzo
  11, §32).
- **Postazioni condivise**: il «proprio interno» è l'interno legato all'utente
  (`extensions.user_id`), non la postazione che occupa (Ruling 10).
- **Rinnovo** di un token (allungare la scadenza): si crea un token nuovo e si revoca il vecchio.
- **Avviso per email** di un token in scadenza: backlog.
- Le voci del backlog della Fase 11 lasciate dai pezzi 1-9 restano nel backlog.

## 4. Anti-obiettivi

- Un token personale che arriva a un livello che l'utente **oggi** non ha, per qualunque strada:
  alla creazione, dopo che l'utente ha perso un ruolo, con il breakglass, con un ruolo cambiato,
  con un modulo che amministra identità.
- Un token che agisce su un interno diverso da quello dell'utente con i comandi sulle chiamate o
  sulle scritture della presenza.
- Un token revocato, scaduto, di un utente disattivato o cancellato, o di un utente che ha perso
  `PersonalTokens`, che funziona ancora anche per una sola richiesta, o un WebSocket che resta
  aperto oltre la rilettura immediata (§11.5).
- Il valore del token nei log, nell'audit, in un `Debug`, in una risposta diversa da quella di
  creazione, in una query string, nel backup.
- Un token personale che legge i contatti personali di un altro utente, o che li legge quando chi
  l'ha creato ha detto di no (`me_access: false`).
- Un token rubato che crea altri token, cambia la password o i ruoli, o rende permanente
  l'accesso (Ruling 6).
- Un messaggio d'errore della v1 con il testo di serde, MongoDB o di una libreria: il dettaglio va
  nel log, al client un codice e un testo nostri.

## 5. Stato attuale

Verificato nel codice il 2026-12-13 (HEAD `6e209ec`):

- **Ingresso** (`api_v1/extract.rs`): `V1Caller { Session { principal, token }, Application(AppPrincipal) }`
  con `audit_name`, `level(module)` (sessione: breakglass = `Scrittura` ovunque, altrimenti
  `effective_level(roles)`; applicazione: voci filtrate da `grantable_to_applications`) e
  `permits`. `V1Tenant { ctx, caller }`; `V1User { ctx, principal, token }` (solo sessione, 403
  `user_required` per un'applicazione); `V1Platform`. `authenticate_bearer_value` (usata anche
  dal WebSocket) chiama `applications::authenticate_token`, segnala i token sconosciuti con
  `security::runner::spawn_api_token_failure`, applica `check_limits` (secchiello per id del
  token in `state.security.api_limits`), controlla `Yggdrasil-Tenant`, scrive l'ultimo uso con
  `applications::touch_last_used`. `recheck_credential` rilegge la credenziale del WebSocket.
- **Token delle applicazioni** (`yggdrasil_auth::app_token`): `ApplicationDoc`, `AppTokenDoc`
  (`Debug` a mano senza `secret_hash`), `generate_token`, `parse_token` (prefisso fisso `yggt`,
  id di 16 esadecimali, segreto di 43 alfanumerici, SHA-256 confrontato con `subtle`),
  `token_prefix`. Servizio `services::applications`: `TokenStatus`, `TokenView`, `CreatedToken`
  (`Debug` senza valore), `AppPrincipal`, `TokenRejection { Unknown, Expired, Revoked, Disabled,
  Internal }`, `MAX_ACTIVE_TOKENS` = 5, `authenticate_token`, `touch_last_used`,
  `credentials_changed` sul bus dopo revoca, sospensione, modifica e cancellazione.
- **Errori** (`api_v1/error.rs`): `unauthenticated`, `forbidden`, `tenant_mismatch`,
  `password_change_required`, `user_required`, `token_expired`, `token_revoked`,
  `application_disabled`, `rate_limited`, `too_many_connections`, `invalid_field` (422
  `validation`), mappatura di `ServiceError` (`LimitReached` → 409 `limit_reached`,
  `Forbidden` → 403).
- **Rotte `me`**: `api_v1/me.rs` (`GET /api/v1/me`, `POST /api/v1/me/password`, `SelfRoute`) e
  `api_v1/personal.rs` (contatti e scelte personali, `V1User`); `api_v1/credential.rs`
  (`GET /api/v1/credential`, `kind` `session` o `application`). `V1User` è usato anche da
  `users.rs`, `roles.rs`, `applications.rs`, `webhooks.rs` e dalle due rotte del legame
  utente-interno in `extensions.rs`.
- **Ambiti**: `services::call_control::CallScope { All, Only(String) }` con `scope_of(caller)` →
  `All` con `CallControl: Scrittura`; `api_v1/calls.rs` usa `write_scope` per i comandi e
  `CallScope::All` fisso per elenco e dettaglio (commento «pezzo 10: usare scope_of quando Only
  sarà attivo»). `services::presence::PresenceScope { All, Only(String) }` con `scope_of`
  (`All` con `Presence: Elenco`); con `Only` un altro interno è 404.
- **Utenti** (`services::users`): `update_user` con `active: false` chiude le sessioni
  (`delete_user_sessions`); `delete_user` cancella utente, assegnazione, sessioni, legame
  all'interno e dati personali; `reset_password` mette `must_change_password` e chiude le
  sessioni; `change_own_password` chiude le altre sessioni. Un interno ha al più un utente e un
  utente al più un interno (`set_user_link`, `Conflict` se già legato altrove).
- **Ruoli e livelli**: `yggdrasil_acl::{Module (22 moduli, ultimo Presence), Level, GrantEntry,
  grants_within, own_levels, grantable_to_applications (falso per Users e Applications)}`,
  `resolve_effective_roles`, `is_elevated` (breakglass). `services::actor::Actor::tenant` usa i
  ruoli senza breakglass. Seed delle ACL alla versione 12, `USER_MIGRATIONS` alla 5.
- **WebSocket** (`events/ws.rs`): `credential_key` (`token:<id>` o `user:<user_id>`, al più 10
  connessioni per credenziale), `expiry_of` (solo applicazioni), rilettura ogni 30 secondi e
  subito su `credential_notices`.
- **Audit**: `services::audit` con `application_actor` = `applicazione:<id>`, azioni
  `application.*`, `user.*`.
- **Pannello**: gruppo «Personale» con «I miei contatti» (`/:tenant/admin/me/contacts`, ogni
  sessione), gruppo «Utenti e ruoli» (`users_nav_group`: utenti e ruoli con `Users: Elenco`,
  applicazioni con `Applications: Elenco`), pagine `pages/applications.rs` con il dialogo che
  mostra il token una volta, editor dei permessi dei ruoli e delle applicazioni, `Permissions` in
  `yggdrasil-ui/src/server/manage.rs`. La TUI riceve la navigazione da `tenant_nav` (senza il
  gruppo «Personale») e ha `ui/applications.rs`, operazioni `Application*` in `protocol.rs`.
- **Backup**: `backup/catalog.rs`, `applications` e `app_tokens` in `TENANT_INCLUDED`.
- **End-to-end**: ultima sezione `f4k` (`[f4k]=16c` in `e2e_select`); la f4a confronta l'OpenAPI
  escludendo per prefisso le rotte dei pezzi successivi.

## 6. Chi può

### 6.1 Modulo `PersonalTokens`

Modulo RBAC nuovo **`PersonalTokens`** («Token personali», descrizione «Creazione e uso dei
propri token personali per l'API.»), in fondo a `Module::ALL` (che passa a 23). Solo due livelli
hanno effetto: **`Scrittura`** crea i propri token e li fa funzionare; `Nessuno`, `Elenco` e
`Lettura` valgono «nessun token» (detto nella descrizione dell'OpenAPI e nel README)
**[scelta nostra]**. Seed 13: `Scrittura` a `tenant-admin`, `Nessuno` a `privacy-admin`, come
`CallControl` e `Presence`. Un utente normale ottiene i token da un ruolo personalizzato.

- **Proprio** vuol dire dai ruoli assegnati (`Actor::tenant`, `own_levels`): il breakglass non
  conta, né per creare né per usare (Ruling 3).
- Elencare, vedere e revocare **i propri** token non chiede permessi (`SelfRoute`): chi ha perso
  `PersonalTokens` deve poter vedere e revocare quello che aveva **[scelta nostra]**.

### 6.2 L'amministratore

Con il modulo `Users` di oggi **[scelta nostra]**: `Users: Elenco` vede l'elenco dei token del
tenant, `Users: Lettura` il dettaglio, `Users: Scrittura` **propria** (senza breakglass) revoca,
e solo se i livelli propri dell'utente proprietario sono entro i suoi (`require_within` di
`services::users`, stessa regola di disattivazione e reimpostazione della password del pezzo 1):
chi non può disattivare un utente non ne revoca i token. L'amministratore **non** crea token per
altri e non vede mai un valore.

### 6.3 Moduli mai concessi a un token personale

`Users`, `Applications` e `PersonalTokens` **[scelta nostra]**: le identità del tenant e le loro
chiavi si gestiscono con la sessione, con la password e la sua traccia (Ruling 6). Una voce con
uno di questi moduli è 422 `validation` su `grants`. Anche con «tutti i miei permessi» il livello
effettivo su questi tre moduli è `Nessuno`. `grantable_to_applications` aggiunge
`PersonalTokens` (un'applicazione non ha token personali); funzione nuova
`grantable_to_personal_tokens` in `yggdrasil-acl`.

## 7. Permessi di un token

### 7.1 Due forme

- **Tutti i miei permessi**: `grants: null` (o assente alla creazione). Il token segue l'utente:
  vale quello che i ruoli dell'utente danno **a ogni richiesta**, sui moduli concessi (§6.3).
- **Sottoinsieme**: `grants: [{module, level}, …]`, un modulo al più una volta, livelli
  `Elenco`, `Lettura`, `Scrittura` (una voce `Nessuno` è accettata e non si salva). Ogni voce
  deve essere ≤ al livello **proprio** dell'utente sullo stesso modulo **alla creazione**:
  altrimenti 422 `validation` su `grants` con il modulo nel messaggio («Rubrica: livello sopra i
  tuoi permessi») **[scelta nostra]** (l'utente agisce su se stesso: è un dato sbagliato, non una
  scalata su un'altra identità come nel pezzo 2).

### 7.2 Livello effettivo

A ogni richiesta, per ogni modulo `m`:

```text
effettivo(m) = Nessuno                          se m non è concesso ai token personali (§6.3)
             = proprio(m)                       se grants è null
             = min(voce(m), proprio(m))         se grants è una lista (voce assente = Nessuno)
```

dove `proprio(m)` è il livello dai ruoli assegnati **in quel momento**, senza breakglass. Un
utente che perde un ruolo vede i suoi token ridursi dalla richiesta successiva; un utente che ne
guadagna uno lo vede comparire solo nei token «tutti i miei permessi» (Ruling 2). Lo stesso
livello decide la guardia (`v1_permission`), le viste dei servizi (`numbers_visible` =
`PersonalData: Lettura`), i tipi del WebSocket e la vista dei numeri negli eventi.

### 7.3 Dati personali

Campo **`me_access`** (booleano, predefinito `true`): il token entra nelle rotte dei dati
dell'utente (`GET /api/v1/me`, `/api/v1/me/contacts…`, `/api/v1/me/settings`); con `false`, 403
`forbidden`. Non dipende da un modulo RBAC: i dati sono dell'utente **[scelta nostra]**. Un
token con `grants: []` e `me_access: false` non servirebbe a niente: 422 `validation` su `grants`.

## 8. Token

### 8.1 Forma

`yggp_<slug>_<id>_<segreto>`, con le stesse regole di `yggt_` del pezzo 2 (§8.1): slug del
tenant, `<id>` di 16 esadecimali minuscoli casuali (chiave del documento), segreto di 43
alfanumerici da un generatore crittografico. Il prefisso diverso dice all'ingresso in quale
collezione cercare e a chi trova un segreto in un repository che è la chiave di una **persona**
**[scelta nostra]**. Il **prefisso pubblico** è `yggp_<slug>_<id>`. `yggdrasil_auth` generalizza
`generate_token`, `parse_token` e `token_prefix` sul prefisso (`yggt` o `yggp`); la forma del
pezzo 2 non cambia.

### 8.2 Conservazione

Collezione **`personal_tokens`** nel DB del tenant (modulo nuovo `yggdrasil_auth::personal_token`
con `PERSONAL_TOKENS_COLLECTION` e `PersonalTokenDoc`): `_id` = `<id>`, `user_id`, `label`
(facoltativa), `secret_hash` (SHA-256 esadecimale del segreto), `grants` (`null` o lista),
`me_access`, `created_at`, `expires_at` (**obbligatoria**), `last_used_at`, `revoked_at`,
`revoked_by` (nome d'attore). Il valore non si salva mai. `Debug` scritto a mano senza
`secret_hash`; nessun `#[derive(Debug)]` su una struttura che porta il valore.

### 8.3 Risorsa

```json
{
  "id": "3f9a0c1d2e4b5a6f",
  "label": "CRM",
  "prefix": "yggp_acme_3f9a0c1d2e4b5a6f",
  "user": {"id": "…", "username": "mrossi", "display_name": "Mario Rossi"},
  "grants": [{"module": "CallControl", "level": "Scrittura"}],
  "me_access": true,
  "created_at": "2026-12-13T10:00:00Z",
  "expires_at": "2027-03-13T10:00:00Z",
  "last_used_at": null,
  "revoked_at": null,
  "revoked_by": null,
  "status": "active"
}
```

- `grants`: `null` per «tutti i miei permessi», altrimenti la lista salvata nell'ordine di
  `Module::ALL` (solo le voci sopra `Nessuno`). Moduli e livelli con i nomi JSON di oggi (come i
  ruoli e le applicazioni).
- `status`: `active`, `expired`, `revoked`, calcolato come `TokenStatus` del pezzo 2 (revocato
  vince su scaduto). Uno stato «sospeso» (utente disattivato, `PersonalTokens` perso) **non**
  compare nella risorsa: dipende dall'utente, non dal token; il dettaglio lo dice con
  `usable` (§8.4).
- `user`: nelle rotte dell'amministratore; nelle rotte `me` c'è comunque (sempre l'utente stesso).
- Il **dettaglio** (`GET …/{id}`) aggiunge `usable` (booleano: il token funzionerebbe adesso) con
  `unusable_reason` (`expired`, `revoked`, `user_disabled`, `not_allowed`,
  `password_change_required`, o `null`) e
  `permissions`, il livello effettivo di ogni modulo **adesso** (§7.2, come in
  `GET /api/v1/credential`). L'elenco non li calcola (un'interrogazione dei ruoli per utente)
  **[scelta nostra]**.

### 8.4 Creazione

`POST /api/v1/me/tokens` con `{label?, expires_at, grants?, me_access?}` e
`deny_unknown_fields`:
- `label`: 1-60 caratteri dopo il `trim`, facoltativa; non unica.
- `expires_at`: **obbligatoria**, RFC 3339, nel futuro e al più **366 giorni** dopo l'istante
  della richiesta; altrimenti 422 `validation` su `expires_at` (Ruling 4).
- `grants`: §7.1; moduli e livelli letti come stringhe dal handler (un nome sconosciuto è 422 su
  `grants` con un testo nostro, convenzione di 8a).
- Ordine dei controlli: permesso (`PersonalTokens: Scrittura` effettivo dalla guardia, poi
  **proprio** dal servizio: senza, 403 `forbidden`), corpo (422), limiti (409), scrittura.
- **Limiti**: al più **10** token attivi (non revocati e non scaduti) per utente e **500** per
  tenant; oltre, 409 `limit_reached` («al massimo 10 token personali attivi: revocarne uno»)
  **[scelta nostra]**. Conteggio e scrittura sotto `with_admin_lock`, come i token delle
  applicazioni.
- Risposta **201** con la risorsa **più** `value` (il token intero, solo qui), intestazione
  `Location: /api/v1/me/tokens/{id}`. Audit `personal_token.create`.

### 8.5 Revoca

- Dall'utente: `DELETE /api/v1/me/tokens/{id}` → 204; scrive `revoked_at` e `revoked_by` (lo
  `user_id`). Un id di un altro utente, inesistente o malformato: 404, come i personali del pezzo
  2. Già revocato: 204 senza nuova voce d'audit. Scaduto: si revoca comunque (resta la traccia).
- Dall'amministratore: `DELETE /api/v1/personal-tokens/{id}` (§6.2) → 204, stesse regole;
  `revoked_by` è lo `user_id` dell'amministratore.
- Il token revocato resta nell'elenco come `revoked` finché l'utente esiste (traccia, come i
  token delle applicazioni). Ogni revoca chiama `credentials_changed(slug)`.

### 8.6 Ultimo uso

Come il pezzo 2 (§8.5): `last_used_at` alla prima richiesta accettata e poi al più una volta al
minuto per token, con lo stesso registro di `services::api_limits`, chiave `personal:<id>`
(§11.3); la scrittura va in `personal_tokens`.

## 9. Ciclo di vita con l'utente

| Evento | Effetto sui token personali | Codice al Bearer |
|---|---|---|
| Utente disattivato (`active: false`) | sospesi, non revocati: tornano validi se l'utente è riattivato | 401 `user_disabled` |
| Utente riattivato | di nuovo validi (se non scaduti né revocati) | — |
| Password reimpostata dall'amministratore | **tutti revocati** (`revoked_by` = amministratore), una voce `personal_token.revoke_all` | 401 `token_revoked` |
| Password cambiata dall'utente | nessuno | — |
| Utente cancellato | **cancellati** (pulizia di `delete_user`, come i personali) | 401 `unauthenticated` |
| Ruolo tolto o cambiato, ruolo modificato | permessi ridotti dalla richiesta successiva (§7.2) | 403 `forbidden` sulle rotte non più permesse |
| `PersonalTokens: Scrittura` propria persa | sospesi finché non torna | 401 `token_not_allowed` |
| Interno slegato | comandi e scritture della presenza rifiutati (§10) | 403 `extension_required` |
| Tenant sospeso | come ogni credenziale del tenant | 401 `unauthenticated` |

- Disattivazione e permesso perso **sospendono** invece di revocare, come la sospensione di
  un'applicazione (pezzo 2): la decisione è reversibile, e l'amministratore che vuole chiudere
  per sempre revoca dalla pagina «Token personali» o reimposta la password (Ruling 5).
- La reimpostazione della password è il gesto dell'amministratore quando teme che un account sia
  compromesso: chiude sessioni **e** token **[scelta nostra]**. Il cambio della propria password
  no: i token sono credenziali indipendenti, con la loro scadenza (Ruling 5).
- `must_change_password`: un token di un utente con l'obbligo di cambio password è rifiutato con
  403 `password_change_required` (non succede nei flussi normali: la reimpostazione revoca i
  token e un utente nuovo non ne ha; è una difesa in più) **[scelta nostra]**.
- Avvisi immediati (`credentials_changed(slug)` sul bus, §11.5) dopo: revoca di un token,
  `personal_token.revoke_all`, disattivazione, cancellazione, `set_user_roles`, modifica e
  cancellazione di un ruolo (`services::roles`). Le connessioni WebSocket del tenant rileggono la
  credenziale all'istante.

## 10. Proprio interno

Il **proprio interno** è l'interno con `user_id` uguale all'utente del token (al più uno), letto
a ogni richiesta (§11.2). Le postazioni condivise non contano (Ruling 10).

### 10.1 Comandi sulle chiamate (pezzo 5)

`control::scope_of(caller)` diventa:
- sessione, applicazione: come oggi (`All` con `CallControl: Scrittura`);
- **token personale**: `Only(<proprio interno>)` se il livello effettivo (§7.2) è sufficiente
  per la rotta; senza interno legato, 403 `extension_required` («Nessun interno legato
  all'utente.»).

Vale per le **9** rotte dei comandi di `api_v1/calls.rs` (non per le due delle chiamate attive,
§10.3): comandi (`CallControl: Scrittura`) e anche
elenco e dettaglio (`CallControl: Elenco` e `Lettura`), che oggi passano `CallScope::All` fisso:
con un token personale vedono solo le chiamate di cui l'interno è parte (semantica di `Only` del
pezzo 5, §9.2: chiamata di un altro → 404; `extension` nel corpo diverso → 403
`extension_not_allowed`; `extension` facoltativo). Le applicazioni e la sessione restano `All`.

### 10.2 Presenza (pezzo 6)

- `PATCH /api/v1/presence/{extension}` con un token personale: `PresenceScope::Only(<proprio
  interno>)` (un altro interno → 404, semantica del pezzo 6); senza interno legato 403
  `extension_required`.
- `GET /api/v1/presence` e `GET /api/v1/presence/{extension}`: `All` secondo il livello effettivo
  `Presence: Elenco`/`Lettura` **[scelta nostra]**: leggere la presenza dei colleghi è il caso
  d'uso (il CRM che mostra chi è libero) e il livello viene già dai ruoli dell'utente.

### 10.3 Il resto

Chiamate attive (`GET /api/v1/calls/active`), storico, rubrica, interni, eventi e ogni altra rotta
seguono solo il livello effettivo, senza restrizione all'interno: la scomposizione restringe i
comandi del pezzo 5, e un token non vede mai più dell'utente **[scelta nostra]**. Il legame
utente-interno (`PUT`/`DELETE` del pezzo 7a) resta della sola sessione.

## 11. Ingresso

### 11.1 Estrattori

```text
enum V1Caller {
    Session { principal, token },
    Application(AppPrincipal),
    Personal(PersonalPrincipal),         // nuovo
}
PersonalPrincipal {
    user_id, username, token_id, prefix, expires_at,
    grants: Option<Vec<GrantEntry>>,      // del token
    own: BTreeMap<Module, Level>,         // dell'utente, ora, senza breakglass
    me_access: bool,
    extension: Option<String>,            // proprio interno, ora
}
```

- `V1Caller::level` per `Personal`: §7.2. `audit_name`: `personale:<user_id>:<token_id>`
  (funzione `audit::personal_token_actor`) **[scelta nostra]**.
- **`V1User`** (oggi «solo sessione») resta della **sola sessione**: un'applicazione riceve 403
  `user_required` come oggi, un token personale 403 **`session_required`** (codice nuovo,
  «Questa operazione richiede l'accesso con la password.»). Lo usano: utenti, ruoli,
  applicazioni, webhook, legame utente-interno, `POST /api/v1/me/password` e le rotte
  `/api/v1/me/tokens…` (Ruling 6).
- **`V1Me`** (estrattore nuovo): sessione **o** token personale con `me_access: true`; con
  `me_access: false` 403 `forbidden`; un'applicazione 403 `user_required`. Porta `ctx`,
  `user_id` e il `V1Caller` (per l'attore dell'audit). Lo usano `GET /api/v1/me` e tutte le rotte
  di `api_v1/personal.rs` (contatti e scelte personali), che oggi usano `V1User`
  **[scelta nostra]**. Con la sessione `V1Me` si comporta come `V1User` oggi, compresa la
  sessione limitata dall'obbligo di cambio password, che resta ammessa solo su `GET /api/v1/me`
  (`password_change_route` invariata).
- `GET /api/v1/me` con un token personale: stesso corpo, con `permissions` = livelli effettivi
  del token (§7.2), non quelli della sessione.
- La guardia di rotta e `V1Platform` non cambiano: un Bearer personale sulle rotte della
  piattaforma è 401; sulle rotte interne del pannello e sulle server function non vale (solo
  cookie), come il pezzo 2.

### 11.2 Lettura del token

`services::personal_tokens::authenticate(state, raw) -> Result<(TenantContext,
PersonalPrincipal), PersonalTokenRejection>`, in quest'ordine: forma `yggp_…`, slug valido,
tenant esistente e attivo, documento per `_id`, hash uguale (tempo costante), **non revocato**,
**non scaduto**, utente esistente (altrimenti `Unknown`), utente attivo, senza
`must_change_password`, ruoli assegnati (`resolve_effective_roles`, poi `own_levels`),
`PersonalTokens: Scrittura` propria, interno legato (una lettura di `extensions` per
`user_id`). Nessuna cache: ogni richiesta rilegge il DB, come il pezzo 2. `authenticate_bearer_value`
sceglie la funzione dal prefisso (`yggt_` o `yggp_`); un prefisso diverso è 401
`unauthenticated` e conta per il rilevamento, come oggi.

### 11.3 Errori dell'ingresso

| Caso | Stato e codice |
|---|---|
| Bearer malformato, tenant inesistente o sospeso, token inesistente, segreto sbagliato, utente cancellato | 401 `unauthenticated` |
| Token scaduto | 401 `token_expired` |
| Token revocato | 401 `token_revoked` |
| Utente disattivato | 401 `user_disabled` (nuovo) |
| Utente senza `PersonalTokens: Scrittura` propria | 401 `token_not_allowed` (nuovo) |
| Utente con l'obbligo di cambio password | 403 `password_change_required` |
| Token personale su una rotta della sola sessione | 403 `session_required` (nuovo) |
| Token personale con `me_access: false` su una rotta `me` | 403 `forbidden` |
| Comando o scrittura della presenza senza interno legato | 403 `extension_required` (nuovo) |
| Oltre la frequenza | 429 `rate_limited`, `Retry-After` |

- I codici dopo il segreto (`token_expired`, `token_revoked`, `user_disabled`,
  `token_not_allowed`, `password_change_required`) si danno **solo** con il segreto giusto e
  **non** contano per il blocco dell'IP (stessa ragione del Ruling 8 del pezzo 2). Ogni 401 porta
  `WWW-Authenticate: Bearer`.
- Token sbagliati: `spawn_api_token_failure`, regola `WebLogin`, sorgente `api`, come il pezzo 2.
- **Secchiello** per token (60, 10 al secondo) e registro dell'ultimo uso in `ApiLimits`, con
  chiave `personal:<id>` per i token personali (le chiavi dei token delle applicazioni restano
  l'id nudo) **[scelta nostra]**; i rifiuti dopo il segreto consumano il secchiello, come oggi.
- `Yggdrasil-Tenant` diverso dallo slug del token: 403 `tenant_mismatch`.

### 11.4 Credenziale corrente

`GET /api/v1/credential` con un token personale: `kind: "personal"`, `user_id`, `username`,
`token: {id, prefix, expires_at}`, `me_access`, `extension` (proprio interno o `null`),
`permissions` (§7.2). Aggiunta compatibile: i campi nuovi compaiono solo per `personal`. Il
messaggio `authenticated` del WebSocket usa lo stesso corpo (§11.5).

### 11.5 WebSocket degli eventi

Il token personale apre `GET /api/v1/events` nei tre modi del pezzo 3 (§10.1): intestazione,
primo messaggio `{"type": "auth", "token": "yggp_…"}`, mai la query. Con le stesse regole delle
applicazioni:
- `credential_key`: `personal:<token_id>` (al più 10 connessioni per token);
- `expiry_of`: chiusura 4401 `token_expired` all'istante di `expires_at`;
- `recheck_credential`: rilettura con `personal_tokens::authenticate` ogni 30 secondi e subito su
  `credential_notices` (§9); credenziale non più valida → 4401 col codice di §11.3
  (`token_revoked`, `token_expired`, `user_disabled`, `token_not_allowed`, `unauthenticated`);
  tipi e vista dei numeri ricalcolati dai livelli effettivi;
- nessuna restrizione all'interno sugli eventi (§10.3).

## 12. Rotte v1

### 12.1 Elenco

| Metodo e percorso | Ingresso e permesso | Cosa |
|---|---|---|
| `GET /api/v1/me/tokens` | `V1User`, `SelfRoute` | i propri token (filtro `status`), dal più recente |
| `POST /api/v1/me/tokens` | `V1User`, PersonalTokens: Scrittura (+ propria nel servizio) | crea (§8.4) |
| `GET /api/v1/me/tokens/{id}` | `V1User`, `SelfRoute` | dettaglio con `usable` e `permissions` |
| `DELETE /api/v1/me/tokens/{id}` | `V1User`, `SelfRoute` | revoca (§8.5) |
| `GET /api/v1/personal-tokens` | `V1Tenant`, Users: Elenco | i token del tenant (filtri `user_id`, `status`) |
| `GET /api/v1/personal-tokens/{id}` | `V1Tenant`, Users: Lettura | dettaglio |
| `DELETE /api/v1/personal-tokens/{id}` | `V1User`, Users: Scrittura (+ propria ed entro i livelli del proprietario) | revoca (§6.2) |

Un token personale su `POST /api/v1/me/tokens` riceve 403 `forbidden` dalla guardia (il suo
livello su `PersonalTokens` è sempre `Nessuno`, §6.3), sulle altre tre rotte `me/tokens` 403
`session_required` da `V1User`.

Le rotte dell'amministratore usano `V1Tenant` per le letture, ma `Users` non si concede né alle
applicazioni né ai token personali: in pratica solo la sessione (la guardia dà 403 a un Bearer),
come le letture delle applicazioni.

### 12.2 Elenchi

- Ordine dal più recente: cursore su (`created_at`, `_id`) decrescenti in MongoDB, `limit`
  1-200 (predefinito 50), cursore illeggibile 400 `validation` su `cursor`.
- `status`: `active`, `expired`, `revoked` (letto come stringa: altro 422 su `status`); assente:
  tutti. Come filtro MongoDB: `revoked` = `revoked_at` presente; `expired` = `revoked_at` assente
  ed `expires_at` ≤ adesso; `active` = `revoked_at` assente ed `expires_at` > adesso.
- `user_id` (solo amministratore): un id che non è di un utente del tenant dà un elenco vuoto
  (non 404: è un filtro) **[scelta nostra]**.
- `QUERY_FIELDS` impara `user_id` (`status` c'è già dal pezzo 9).

### 12.3 Corpi e regole comuni

Valgono le regole del §7 del pezzo 9: `deny_unknown_fields`, valori del dominio come stringhe con
testi nostri, date RFC 3339 in UTC, JSON rotto 400. Nessun `PATCH`: un token non si modifica, si
crea e si revoca (come i token delle applicazioni) **[scelta nostra]**. Le rotte con `{id}`
cercano il token **prima** di ogni altro controllo che dipende dal token (404 prima di 403 per la
regola del proprietario, §6.2); la guardia di rotta resta prima di tutto (403 prima di 404).

## 13. Errori

La tabella del §16 di 7a, del §17 di 8b e del §14 del pezzo 9 vale com'è, con in più quelli di
§11.3 e:

| Caso | Stato e codice |
|---|---|
| Token inesistente, malformato, di un altro utente (rotte `me`) o di un altro tenant | 404 `not_found` |
| Creazione senza `PersonalTokens: Scrittura` propria (es. solo breakglass) | 403 `forbidden` |
| Revoca dell'amministratore senza `Users: Scrittura` propria o con un proprietario più forte | 403 `forbidden` |
| `expires_at` assente, non RFC 3339, passata o oltre 366 giorni | 422 `validation` su `expires_at` |
| `label` vuota o oltre 60 caratteri | 422 `validation` su `label` |
| Modulo o livello sconosciuto, doppione, modulo mai concesso, livello sopra i propri, token inutile | 422 `validation` su `grants` |
| Oltre 10 token attivi per utente o 500 per tenant | 409 `limit_reached` |
| Filtro `status` sconosciuto | 422 `validation` su `status` |

I tre codici nuovi d'ingresso (`user_disabled`, `token_not_allowed`, `session_required`) e
`extension_required` hanno un costruttore in `ApiError` e un test di mappatura.

## 14. Permessi e inventario

- `PermissionDeclaration` per `POST /api/v1/me/tokens` (`PersonalTokens`, `Scrittura`,
  operazione `api_v1.me.tokens.create`) e per le 3 rotte dell'amministratore (`Users`, `Elenco` /
  `Lettura` / `Scrittura`, operazioni `api_v1.personal_tokens.<azione>`); `SelfRoute` con il
  motivo per le altre 3 rotte `me`.
- `GET /api/v1/permissions/modules` aggiunge `grantable_to_personal_tokens` (falso per `Users`,
  `Applications`, `PersonalTokens`) e porta `grantable_to_applications` a falso anche per
  `PersonalTokens`: aggiunta compatibile.
- Gli inventari esistenti (`every_v1_route_is_documented_and_vice_versa`,
  `every_v1_route_declares_permission`) coprono le rotte nuove senza cambiare logica.

## 15. Audit

Azioni nuove del tenant (`services::audit`):
- `personal_token.create`, soggetto `<username>: <id del token> (<etichetta>)`, con i permessi
  (`tutti` o l'elenco `Modulo: Livello`), `me_access` e la scadenza;
- `personal_token.revoke`, stesso soggetto; attore il proprietario o l'amministratore;
- `personal_token.revoke_all`, soggetto `<username>: <n> token`, nella reimpostazione della
  password.

Mai il valore, il segreto né l'hash. Ogni scrittura fatta **con** un token personale scrive le
voci di oggi con attore `personale:<user_id>:<token_id>`. Nessuna voce per le letture (salvo gli
export già registrati) né per le cancellazioni a cascata con l'utente (`user.delete` basta).

## 16. Segreti e log

- Il valore esce solo nella risposta 201 di `POST /api/v1/me/tokens`, nel valore di ritorno della
  server function del pannello e dell'operazione della TUI che creano il token; `CreatedPersonalToken`
  con `Debug` senza valore (come `CreatedToken`).
- Log dell'ingresso e del servizio: id del token, slug, `user_id`, codici; mai il valore, il
  segreto, l'hash, l'intestazione `Authorization`.
- Backup: `personal_tokens` in `TENANT_INCLUDED` con il solo hash; un ripristino rimette in
  funzione i token attivi al momento del backup, come i token delle applicazioni (Ruling 19 del
  pezzo 2, scritto nel README).

## 17. Modello dati, migrazioni, backup

- **`USER_MIGRATIONS` versione 6**: collezione `personal_tokens` con gli indici
  `{user_id: 1, created_at: -1, _id: -1}` (elenco dell'utente e conteggio) e
  `{created_at: -1, _id: -1}` (elenco del tenant); `down` toglie gli indici.
- **Seed delle ACL 13**: modulo `PersonalTokens` (§6.1), con `up` e `down` come il 12.
- **Backup**: `personal_tokens` in `TENANT_INCLUDED`; test accanto a
  `applications_and_tokens_are_backed_up`.
- `delete_user` cancella i token dell'utente fra le pulizie (dopo i dati personali; un errore
  resta nel log come gli altri: un token orfano non funziona comunque, §11.2).

## 18. Componenti del server

- `yggdrasil_acl`: `Module::PersonalTokens` (etichetta, descrizione), `grantable_to_personal_tokens`,
  `grantable_to_applications` aggiornato, seed 13.
- `yggdrasil_auth::personal_token`: costanti, `PersonalTokenDoc`, generazione e lettura con il
  prefisso `yggp` (sulle funzioni generalizzate di `app_token`).
- `services::personal_tokens`: creazione, elenchi (proprio e del tenant), dettaglio con
  `usable`/`permissions`, revoca (propria e dell'amministratore), `revoke_all_of_user`,
  `delete_all_of_user`, `authenticate` (§11.2), `effective_level` (§7.2, puro e testato da solo).
- `services::users`: `update_user` (disattivazione → avviso), `delete_user` (→ cancellazione dei
  token e avviso), `reset_password` (→ `revoke_all_of_user` e avviso), `set_user_roles` (→
  avviso); `services::roles`: modifica e cancellazione di un ruolo → avviso.
- `services::call_control::scope_of` e `services::presence::scope_of` imparano `Personal`
  (§10); `api_v1/calls.rs` usa `scope_of` anche per elenco e dettaglio (togliendo i due commenti
  «pezzo 10»); `api_v1/presence.rs` usa `Only` solo per il `PATCH` di un token personale.
- `api_v1/extract.rs`: `V1Caller::Personal`, `V1Me`, `session_required` in `V1User`,
  `authenticate_bearer_value` e `recheck_credential` per i due prefissi; `api_v1/credential.rs`;
  `events/ws.rs` (`credential_key`, `expiry_of`).
- `api_v1/me_tokens.rs` (4 rotte) e `api_v1/personal_tokens.rs` (3 rotte), ciascuno con `ROUTES`
  e `Doc`, aggiunti ad `all_routes()` e `openapi()`.
- `api_v1/personal.rs` e `GET /api/v1/me` passano a `V1Me`.

## 19. Pannello (solo componenti e blocchi rust-ui)

Il pannello cambia: due pagine nuove e la navigazione, tutte con server function sui servizi
(decisione 3 della scomposizione), testi in `yggdrasil-ui/src/personal_tokens.rs`, nessun
controllo nativo né shell a mano.

1. **«I miei token»** (`/:tenant/admin/me/tokens`, rotta nuova in `app.rs`), voce del gruppo
   «Personale» sotto «I miei contatti», per **ogni** sessione del tenant (come «I miei
   contatti»). `PageHeader` con «Nuovo token» (`Button`) solo con `PersonalTokens: Scrittura`
   propria; senza, un `Alert` («Per creare token personali serve il permesso Token personali.»).
   `Table` con etichetta, prefisso (`Badge` monospazio), permessi («Tutti i miei permessi» o
   «N moduli»), accesso ai miei dati (sì/no), scade, ultimo uso, stato (`Badge`: «Attivo»,
   «Scaduto», «Revocato»); azione «Revoca» con `AlertDialog`; stato vuoto con `Empty`; «Carica
   altri» a cursore come l'elenco delle applicazioni.
   **Dialogo «Nuovo token»** (`Dialog`): `Field` + `Input` per l'etichetta; `Select` della
   scadenza (7, 30, 90, 180, 365 giorni; predefinito 90) **[scelta nostra]** (la v1 accetta
   qualunque istante entro 366 giorni; il pannello offre scelte fisse, senza selettore di date);
   `Switch` «Tutti i miei permessi» (acceso di base); spento, l'**editor dei permessi** dei ruoli
   e delle applicazioni con le sole righe dei moduli concessi (§6.3) e i livelli sopra i propri
   disabilitati con la spiegazione; `Checkbox` «Accesso ai miei dati (contatti e scelte
   personali)», spuntata di base. Dopo la creazione, **lo stesso dialogo** che mostra il token di
   un'applicazione una volta, con copia e avviso.
2. **«Token personali»** (`/:tenant/admin/personal-tokens`, rotta nuova), voce del gruppo
   «Utenti e ruoli» con `Users: Elenco` (in `users_nav_group`). `Table` con utente, etichetta,
   prefisso, stato, scade, ultimo uso; filtri con `Select` (utente, stato); «Carica altri»;
   «Revoca» con `AlertDialog` solo dove permesso (§6.2, calcolato dal servizio come
   `user_actions`); una riga apre uno `Sheet` col dettaglio (permessi effettivi adesso, `usable`
   e motivo).
3. **Editor dei ruoli e delle applicazioni**: il modulo nuovo compare nei ruoli (generati da
   `Module::ALL`) e non nelle applicazioni (`grantable_to_applications`). `Permissions` in
   `server/manage.rs` impara `personal_tokens`.
4. **Utenti**: il dialogo «Reimposta la password» dice che anche i token personali saranno
   revocati; «Disattiva» che i token restano sospesi.

Server function nuove in `ui_personal_tokens.rs`, dichiarate come le altre (il test
`ui_routes_declared` le conta).

## 20. TUI

Stesse funzioni e stesse regole del pannello: schermata **«I miei token»** (elenco, nuovo token
con etichetta, scadenza fra le stesse scelte, «tutti i miei permessi» o editor dei permessi,
accesso ai miei dati; valore mostrato una volta; revoca) e schermata **«Token personali»**
dell'amministratore (elenco con filtro per utente e stato, dettaglio, revoca). La navigazione
della TUI viene da `tenant_nav`: «Token personali» con `Users: Elenco` nel gruppo degli utenti;
«I miei token» come voce sempre presente (la TUI non ha il gruppo «Personale»: la posizione
esatta è del costruttore). Operazioni nuove in `protocol.rs`: `MyTokensList`, `MyTokenGet`,
`MyTokenCreate`, `MyTokenRevoke`, `PersonalTokensList`, `PersonalTokenGet`,
`PersonalTokenRevoke` (aggiornare il conteggio di `op_name_is_the_wire_tag_for_every_variant`).
Il valore esce solo nella risposta di `MyTokenCreate`.

## 21. OpenAPI

- Tag `personal-tokens` (rotte dell'amministratore) con la descrizione del modello (§7, §9, §10);
  rotte `me/tokens` nel tag `me`.
- Schema di sicurezza `bearer` esistente: la descrizione dice i due prefissi (`yggt_`
  applicazioni, `yggp_` personali) e la differenza; le rotte che accettano un token personale
  restano `security(("bearer" = []), ("session" = []))`; le rotte `me/tokens` solo `session`.
- Schemi: `PersonalTokenBody`, `PersonalTokenDetailBody` (con `usable`, `unusable_reason`,
  `permissions`), `PersonalTokenCreated` (con `value`), `NewPersonalTokenBody`,
  `PersonalTokenUserBody`; `CredentialBody` aggiunge `me_access` ed `extension` (facoltativi).
- Risposte documentate: 200, 201, 204, 400, 401, 403, 404, 409, 422, 429 e 500 dove accadono.

## 22. Rotte v1: elenco esatto

| # | Metodo | Percorso | Ingresso | Audit |
|---|---|---|---|---|
| 1 | GET | `/api/v1/me/tokens` | sessione, `SelfRoute` | — |
| 2 | POST | `/api/v1/me/tokens` | sessione, PersonalTokens: Scrittura propria | `personal_token.create` |
| 3 | GET | `/api/v1/me/tokens/{id}` | sessione, `SelfRoute` | — |
| 4 | DELETE | `/api/v1/me/tokens/{id}` | sessione, `SelfRoute` | `personal_token.revoke` |
| 5 | GET | `/api/v1/personal-tokens` | Users: Elenco | — |
| 6 | GET | `/api/v1/personal-tokens/{id}` | Users: Lettura | — |
| 7 | DELETE | `/api/v1/personal-tokens/{id}` | sessione, Users: Scrittura propria, proprietario entro i propri livelli | `personal_token.revoke` |

Rotte esistenti che cambiano comportamento (non nuove): `GET /api/v1/me`, le 12 rotte di
`personal.rs` (accettano il token personale con `me_access`), `GET /api/v1/credential`,
`GET /api/v1/events`, le 9 rotte dei comandi di `calls.rs` (ambito `Only`; non le due
delle chiamate attive), `PATCH /api/v1/presence/{extension}`,
`GET /api/v1/permissions/modules` (campo nuovo), e ogni rotta della sola sessione (`session_required`
al token personale).

## 23. Test Rust

Nessun test da convertire. Nuovi o estesi:
- **unitari**: `effective_level` (null, lista, voce sopra il proprio dopo un cambio di ruolo,
  moduli mai concessi, breakglass ignorato); forma `yggp_` e `yggt_` (generazione, lettura, un
  prefisso non scambia collezione); `Debug` di documento e creazione senza segreti; validazione di
  `expires_at` (passata, 366 giorni esatti, oltre) con l'orologio iniettato;
  `grantable_to_personal_tokens`; scope delle chiamate e della presenza per `Personal`;
- **`personal_tokens_service.rs`** (MongoDB del pool): creazione e limiti (10 per utente, 500
  per tenant, sotto il blocco); `authenticate` in ogni ramo di §11.2; ciclo di vita di §9
  (disattivazione e riattivazione, reimpostazione → revocati, cambio della propria password →
  invariati, cancellazione → cancellati, ruolo tolto → livelli ridotti, `PersonalTokens` tolto →
  `token_not_allowed`, interno slegato); avvisi `credentials_changed`;
- **`api_v1_personal_tokens.rs`**: 200/401/403 per le 7 rotte; `value` solo nel 201; 404 per il
  token di un altro utente; revoca dell'amministratore e i suoi 403 (proprietario più forte,
  solo breakglass); tutti i 422 e 409 di §13; filtri e cursore;
- **ingresso con un token personale** (in `api_v1_bearer.rs` o file nuovo): `credential`,
  `me` con e senza `me_access`, `session_required` su `me/password`, `me/tokens`, utenti,
  applicazioni, webhook e legame utente-interno; 401 sulla piattaforma e sulle rotte interne del
  pannello; codici di §11.3 e rilevamento solo per `unauthenticated`; secchiello con chiave
  `personal:`; `tenant_mismatch`; audit con attore `personale:…`;
- **`api_v1_call_commands.rs`** e **`api_v1_presence.rs`**: con un token personale, `Only` sul
  proprio interno, `extension_not_allowed`, 404 per l'interno di un altro, `extension_required`
  senza interno; elenco e dettaglio filtrati;
- **WebSocket** (`events_ws.rs`): apertura con `yggp_` nei tre modi, chiusura 4401
  `token_revoked` alla revoca e `user_disabled` alla disattivazione, chiusura alla scadenza;
- **backup**: classificazione di `personal_tokens`;
- **pannello e TUI**: funzioni di conversione e protocollo come quelli delle applicazioni.

Regole: quelle del §22 della spec di 7a; test con `packaging/dev/test.sh` e filtro.

## 24. Prova end-to-end: sezione f4l

Su debian-12 e alpine-3.22, dopo la `f4k` e prima della 17, con `[f4l]=16c` in `e2e_select` (e
`f4l` fra i nomi noti e nell'elenco in testa allo script). Dati con il prefisso `f4l` (utenti,
ruoli, file `/root/f4l-*`, variabili `f4l_`); interni e porte dei telefoni SIPp liberi
verificati dal Task 1 con grep (proposta: riusare due `vmphone.py` come la f4e).

1. **Preparazione**: ruolo `f4l-scrivania` (`PersonalTokens`, `CallControl`, `Presence`:
   Scrittura; `Contacts`, `ActiveCalls`: Elenco; `Cdr`: Lettura); utente `f4l-mario` con il ruolo,
   legato all'interno A (con telefono); utente `f4l-anna` legato all'interno B; login di
   `f4l-mario` col cambio della password iniziale; utente `f4l-privacy` con `tenant-admin` e
   `privacy-admin` dati dalla piattaforma (come la f4k).
2. **Contratto**: l'OpenAPI ha esattamente le 7 rotte (filtro `/api/v1/me/tokens` e
   `/api/v1/personal-tokens`); f4a aggiornata con i due prefissi.
3. **Creazione** con la sessione di `f4l-mario`: token «crm» a 90 giorni con tutti i permessi →
   201, `value` `yggp_acme_…`, `Location`; `GET` senza `value`; `expires_at` assente, passata, a
   400 giorni → 422; `grants` con `Users` → 422; con `PersonalData: Lettura` → 422 (sopra i
   propri); `grants: []` e `me_access: false` → 422; altri nove token (dieci attivi), l'undicesimo
   → 409 `limit_reached`, poi i nove revocati (204).
4. **Uso**: `GET /api/v1/credential` → `kind: personal`, `extension` = A, permessi del ruolo;
   `GET /api/v1/me` 200; un contatto personale creato, letto e cancellato; `GET /api/v1/contacts`
   200; `POST /api/v1/me/password` e `GET /api/v1/me/tokens` → 403 `session_required`;
   `GET /api/v1/users` e `GET /api/v1/personal-tokens` → 403 `forbidden`; una rotta della
   piattaforma e una rotta interna del pannello → 401; `Yggdrasil-Tenant: beta` → 403
   `tenant_mismatch`.
5. **Sottoinsieme**: token «lettore» con `Contacts: Elenco` e `me_access: false`:
   `GET /api/v1/contacts` 200, `POST /api/v1/contacts` 403, `GET /api/v1/cdr` 403,
   `GET /api/v1/me/contacts` 403 `forbidden`.
6. **Proprio interno**: con «crm», click-to-call senza `extension` verso B → 202, B squilla e
   risponde (telefoni `vmphone.py` come la f4e); `GET /api/v1/calls` ha solo la chiamata di A; click-to-call con `extension` = B →
   403 `extension_not_allowed`; riaggancio → 204. `PATCH /api/v1/presence/A` → 200, `…/B` → 404,
   `GET /api/v1/presence` vede A e B. Con la sessione dell'amministratore il legame di A si toglie:
   click-to-call e `PATCH` della presenza → 403 `extension_required`; legame rimesso.
7. **Eventi**: client WebSocket della f4c con il primo messaggio `auth` e «crm» →
   `authenticated` con `kind: personal`; riceve gli eventi `call.*` di una chiamata di A.
8. **Permessi che seguono l'utente**: l'amministratore toglie `Cdr` al ruolo → `GET /api/v1/cdr`
   con «crm» 403 alla richiesta successiva; toglie `PersonalTokens` → 401 `token_not_allowed` e il
   WebSocket si chiude con 4401 `token_not_allowed`; ruolo ripristinato → 200.
9. **Utente**: disattivato → 401 `user_disabled`; riattivato → 200. Password reimpostata
   dall'amministratore → «crm» 401 `token_revoked`, voce `personal_token.revoke_all`.
10. **Amministratore**: nuovo login di `f4l-mario` con il cambio della password imposto dalla
    reimpostazione, nuovo token; `GET /api/v1/personal-tokens?user_id=…`
    lo elenca senza valore; `DELETE` → 204 e il token → 401 `token_revoked`. Un token di
    `f4l-privacy` (che ha `PersonalTokens` da `tenant-admin`) non si revoca con la sessione
    dell'amministratore di acme della 16c (solo `tenant-admin`, senza `PersonalData`) → 403
    `forbidden`; lo revoca `f4l-privacy` stesso → 204.
11. **Scadenza**: token con `expires_at` a 70 secondi → 200, poi 401 `token_expired`.
12. **Pannello e TUI**: le pagine «I miei token» e «Token personali» rispondono con il prefisso
    del token in elenco e senza valore (stesso modo delle sezioni precedenti per le pagine); le
    operazioni `MyTokensList` e `PersonalTokensList` della TUI danno lo stesso elenco.
13. **Cancellazione**: utente con un token attivo cancellato → il token 401 `unauthenticated`,
    l'elenco dell'amministratore per quell'utente è vuoto.
14. **Audit e riservatezza**: voci `personal_token.create`, `personal_token.revoke`,
    `personal_token.revoke_all`, scritture fatte col token con attore `personale:…`; i valori dei
    token (letti dai file della sezione) assenti dal log del servizio, dall'audit, dal backup del
    tenant e da ogni risposta salvo il 201.
15. **Pulizia** in ordine inverso, ognuna col suo `check`: token, utenti, ruolo, legami, telefoni
    fermati; in caso di `FALLITO` una funzione `f4l_restore` riporta almeno i legami degli
    interni (lezione della f4i, f4j e f4k).

## 25. Documenti

README (sezione «Token personali» dopo «Webhook»: chi li crea, permesso `PersonalTokens`,
scadenza obbligatoria, «tutti i miei permessi» o sottoinsieme, `me_access`, proprio interno,
ciclo di vita con l'utente, codici d'errore, amministratore, ripristino da backup),
`packaging/README` (`f4l`), JOURNAL, STATE (prossima azione: pezzo 11), roadmap (Fase 4: pezzo
10 chiuso), scomposizione (nota datata alla chiusura).

## 26. Lasciato a chi costruisce

Disposizione interna dei moduli, nomi delle strutture e degli aiuti non fissati qui, ordine dei
campi, testi esatti dei messaggi e del pannello, posizione della voce «I miei token» nella TUI,
nomi dei test non elencati, scelta fra leggere l'interno legato all'autenticazione o alla prima
rotta che lo usa (purché ogni richiesta lo rilegga).

## 27. Rischi

- **Tante rotte toccate dall'estrattore**: `V1Caller` cresce di una variante e `V1User`/`V1Me`
  cambiano l'ingresso di 13 rotte esistenti; ogni `match` su `V1Caller` va rivisto (oggi
  `credential.rs`, `mod.rs` della sonda, `events/ws.rs`, `webhooks.rs`, i test di
  `services/events.rs`). Il compilatore trova i `match` esaustivi; il Task 3 cerca anche i
  `let … else` e le guardie su `Session`.
- **Costo per richiesta**: l'autenticazione di un token personale legge token, utente, ruoli e
  interno (quattro letture contro le due delle applicazioni). Accettato: nessuna cache, così una
  revoca o un ruolo tolto valgono subito.
- **Ruoli modificati**: un ruolo cambiato tocca i token di tutti i suoi utenti; l'avviso sul bus
  è per tenant e fa rileggere tutte le connessioni del tenant (al più 200).
- **Chiave del secchiello**: cambiare la chiave dei token personali rispetto a quelli delle
  applicazioni tocca `ApiLimits` e i suoi test; un errore farebbe condividere il secchiello fra
  due token con lo stesso id (probabilità trascurabile, ma la prova esiste).

## 28. Approcci considerati

### 28.1 Dove stanno i token personali

| | Cosa | Contro |
|---|---|---|
| A | in `app_tokens` con un `owner` utente | ogni lettura delle applicazioni deve escluderli; regole diverse nella stessa collezione |
| **B** | collezione propria `personal_tokens`, prefisso `yggp_` | un modulo e una migrazione in più |

Scelta: **B**.

### 28.2 Permessi del token

| | Cosa | Contro |
|---|---|---|
| A | copia dei livelli dell'utente alla creazione | un ruolo tolto non riduce il token: viola la scomposizione |
| **B** | minimo fra voci del token e livelli correnti, o «tutti» dinamico | quattro letture per richiesta |

Scelta: **B**.

### 28.3 Chi crea i token

| | Cosa | Contro |
|---|---|---|
| A | ogni utente del tenant | ogni account diventa una chiave API senza che l'amministratore lo decida |
| **B** | modulo `PersonalTokens` | un ruolo da dare a chi li vuole |
| C | sotto `Users` | chi può avere un token potrebbe gestire gli utenti |

Scelta: **B**.

### 28.4 Gestione dei token con un token

| | Cosa | Contro |
|---|---|---|
| **A** | solo con la sessione | un integratore non ruota da sé con uno script |
| B | anche con un token personale | un token rubato si perpetua creando token nuovi |

Scelta: **A**.

### 28.5 Dividere il pezzo

| | Cosa | Contro |
|---|---|---|
| A | 10a (servizio, ingresso, rotte) e 10b (pannello, TUI, f4l) | due piani per 7 rotte; la prova dopo |
| **B** | un pezzo solo, 8 task | un piano più lungo |

Scelta: **B**.

## 29. Ordine dei lavori

Branch `feat/phase4-personal-tokens` da `develop`. Regole delle memorie del progetto: test solo
con `packaging/dev/test.sh` e filtro, `--all` solo a fine pezzo, mai `cargo test` in background o
in parallelo fra agenti, worktree con `target` proprio, `cargo clean` fra i task oltre la soglia.

## 30. Task del piano (indicativi)

1. **Contratti comuni**: `Module::PersonalTokens` e seed 13, `grantable_to_personal_tokens`,
   `yggdrasil_auth::personal_token` (prefisso generalizzato), migrazione 6, catalogo del backup,
   azioni d'audit e `personal_token_actor`, costruttori dei codici nuovi in `ApiError`, moduli
   v1 vuoti in `all_routes()` e `openapi()`, `QUERY_FIELDS`; valori liberi della f4l (interni,
   porte, nomi).
2. **Servizio**: `services::personal_tokens` (§8, §9, §11.2), cascate e avvisi in `users` e
   `roles`, `personal_tokens_service.rs`.
3. **Ingresso**: `V1Caller::Personal`, `V1Me`, `session_required`, `authenticate_bearer_value` e
   `recheck_credential`, chiave del secchiello, `credential`, WebSocket, `personal.rs` e `me` su
   `V1Me`, test d'ingresso e del WebSocket. Dopo il Task 2.
4. **Proprio interno**: `scope_of` delle chiamate e della presenza, `calls.rs` e `presence.rs`,
   test. Dopo il Task 3.
5. **Rotte v1**: `me_tokens.rs`, `personal_tokens.rs`, `permissions/modules`,
   `api_v1_personal_tokens.rs`. Dopo il Task 3, in parallelo al 4 (nessun testcontainer in
   parallelo).
6. **Pannello e TUI** (§19, §20). Dopo il Task 2; worktree.
7. **Sezione f4l** e filtro della f4a.
8. **Giri completi** su debian-12 e alpine-3.22, suite della workspace, documenti (§25).

## 31. Conteggio finale

- Rotte v1 nuove: **7** (4 `me` con la sola sessione, 3 dell'amministratore); 4
  `PermissionDeclaration` e 3 `SelfRoute`.
- Rotte vecchie tolte: 0. Rotte interne del pannello: 0.
- Rotte esistenti che cambiano ingresso o ambito: 13 su `V1Me` (`me` e i 12 personali), 9 dei
  comandi, il `PATCH` della presenza, `credential`, `events`, `permissions/modules` (§22), più
  il codice `session_required` sulle rotte `V1User`.
- Collezioni nuove: 1 (`personal_tokens`, nel backup). Migrazioni: utenti 6, seed ACL 13.
- Task: 8.

## 32. Note per i pezzi successivi

- **Pezzo 11 (Web CTI)**: il permesso dedicato della Web CTI è il candidato naturale per i
  comandi e la presenza sul proprio interno **senza** `CallControl`/`Presence` del tenant; se la
  sua spec lo decide, lo stesso permesso vale anche per `scope_of` dei token personali (§10), con
  una nota datata in questa spec.
  - Nota (2026-12-14, pezzo 11): deciso nel pezzo 11 (Ruling 11 della sua spec): `WebCti:
    Scrittura` apre `scope_of` di comandi e scrittura della presenza ai token personali, sul
    proprio interno, anche senza `CallControl` e `Presence`, con la guardia alternativa
    `v1_permission_or_own_extension` e l'inventario `OwnExtensionRoute` sulle 10 rotte; la sessione
    sulla v1 resta a `CallControl`/`Presence`, e `WebCti` da solo non apre nessun'altra rotta v1
    (chiamate attive, storico, WebSocket v1: invariati). La regola di parte di `Only` è stata
    estesa: chi ha trasferito la chiamata (`transferred_out` in `data.call`) non ne è più parte e
    ha 409 `not_a_party` come per le chiamate altrui; chi l'ha ricevuta (`transferred_in`) lo è.
    Vale anche per i token personali con `CallControl` e per ogni `Only`.
- **Fase 11, backlog**: gestione degli utenti con un token (integrazione HR), revoca del token
  corrente da sé, rinnovo, avviso di scadenza.

## 33. Scelte prese in autonomia

1. Ruling: il pezzo 10 non si divide — 7 rotte e 8 task stanno sotto le soglie di ~25 rotte e
   ~10 task, il peso è nell'ingresso e nei test — costo: un piano lungo.
2. Ruling: livello effettivo = minimo fra le voci del token e i livelli correnti dei ruoli
   dell'utente, ricalcolato a ogni richiesta, con «tutti i miei permessi» dinamico — «mai più
   dell'utente, anche se perde permessi dopo» per costruzione — costo: quattro letture del DB per
   richiesta; un token «tutti» cresce quando l'utente riceve un ruolo nuovo.
3. Ruling: il breakglass non conta mai per i token personali, né per crearli né per usarli —
   l'elevazione è temporanea e legata alla sessione dell'emergenza — costo: chi è dentro per
   breakglass non crea token.
4. Ruling: scadenza obbligatoria, al più 366 giorni — la chiave di una persona non deve vivere
   oltre il suo rapporto col tenant senza che nessuno la rinnovi — costo: un'integrazione
   personale va rinnovata almeno una volta l'anno.
5. Ruling: disattivazione e perdita di `PersonalTokens` sospendono i token, la reimpostazione
   della password li revoca, la cancellazione li cancella, il cambio della propria password non li
   tocca — reversibile ciò che l'amministratore può voler annullare, definitivo il gesto da
   account compromesso — costo: un utente riattivato dopo mesi ritrova i token non scaduti.
6. Ruling: utenti, ruoli, applicazioni, webhook, legame utente-interno, password e gli stessi
   token personali si gestiscono solo con la sessione (`session_required`); `Users`,
   `Applications` e `PersonalTokens` mai concessi a un token — un token rubato non crea identità
   né si perpetua — costo: l'integrazione HR resta nel backlog; la rotazione si fa dal pannello.
7. Ruling: modulo RBAC nuovo `PersonalTokens` con il solo livello `Scrittura` significativo, seed
   a `tenant-admin` — l'amministratore decide chi ha chiavi API personali — costo: un modulo con
   tre livelli che valgono «nessuno».
8. Ruling: l'amministratore vede con `Users: Elenco`/`Lettura` e revoca con `Users: Scrittura`
   propria entro i livelli del proprietario, senza crearne né vederne i valori — stessa regola
   della disattivazione — costo: un amministratore senza `PersonalData` non revoca i token del
   responsabile della privacy (lo fa disattivandolo chi può, o la piattaforma).
9. Ruling: con un token personale i comandi sulle chiamate chiedono comunque `CallControl` al
   livello della rotta e valgono solo sul proprio interno, anche per elenco e dettaglio; senza
   interno 403 `extension_required` — lettura letterale della scomposizione, mai più dell'utente —
   costo: un utente senza `CallControl` non fa click-to-call col token finché il pezzo 11 non
   decide sul suo permesso; dare `CallControl` a un utente gli dà con la sessione tutti gli
   interni.
10. Ruling: proprio interno = interno legato (`extensions.user_id`), non la postazione occupata
    — il legame è uno a uno e stabile; l'occupazione cambia durante il giorno — costo: chi lavora
    solo da postazioni condivise non usa i comandi col token.
11. Ruling: presenza: scritture solo sul proprio interno, letture di tutti secondo il livello —
    il CRM mostra i colleghi, il token non cambia il non disturbare altrui — costo: la regola
    della presenza è diversa da quella delle chiamate (404 contro 403).
12. Ruling: `me_access` booleano (predefinito vero) per i dati personali, fuori dal RBAC —
    riduzione del token anche sui dati dell'utente senza inventare un modulo — costo: un campo in
    più nella risorsa.
13. Ruling: prefisso `yggp_` e collezione `personal_tokens` — l'ingresso sceglie la collezione
    dal prefisso e i cercatori di segreti distinguono chiavi di persone e di programmi — costo:
    funzioni di `app_token` generalizzate sul prefisso.
14. Ruling: voci sopra i propri livelli alla creazione = 422 su `grants`, non 403 — l'utente
    agisce su se stesso, è un dato sbagliato — costo: diverso dal 403 delle applicazioni.
15. Ruling: al più 10 token attivi per utente e 500 per tenant — bastano per qualche
    integrazione e la rotazione, tengono piccoli elenchi e secchielli — costo: chi ne vuole di
    più revoca.
16. Ruling: codici nuovi `user_disabled`, `token_not_allowed` (401), `session_required`,
    `extension_required` (403), i 401 solo col segreto giusto e fuori dal blocco — chi ha il token
    vero sa perché non funziona, chi indovina vede `unauthenticated` — costo: quattro codici in
    più nel contratto.
17. Ruling: secchiello e ultimo uso con chiave `personal:<id>` — due id casuali di collezioni
    diverse non condividono mai il secchiello — costo: una chiave composta solo per i personali.
18. Ruling: attore dell'audit `personale:<user_id>:<token_id>` — si vede chi e con quale chiave
    — costo: un filtro per utente sull'audit deve conoscere due forme.
19. Ruling: nessun `PATCH` dei token; si crea e si revoca — come i token delle applicazioni, e un
    token non cambia permessi alle spalle di chi lo usa — costo: cambiare etichetta vuol dire un
    token nuovo.
20. Ruling: elencare, vedere e revocare i propri token senza permessi (`SelfRoute`) — chi ha
    perso `PersonalTokens` deve poter chiudere quello che aveva — costo: nessuno.
21. Ruling: `GET /api/v1/me` e le rotte dei personali accettano il token personale con
    `me_access` (estrattore `V1Me`), `V1User` resta della sola sessione — la scomposizione apre i
    personali ai token personali; il resto delle rotte `V1User` amministra identità — costo: due
    estrattori per l'utente.
22. Ruling: il pannello offre scadenze fisse (7, 30, 90, 180, 365 giorni) con un `Select`,
    nessun selettore di date — solo rust-ui, nessun controllo nativo — costo: una data precisa si
    sceglie solo dalla v1.
23. Ruling: pannello cambiato in due pagine nuove («I miei token» nel gruppo «Personale» per ogni
    sessione, «Token personali» in «Utenti e ruoli» con `Users: Elenco`) più gli avvisi nei
    dialoghi degli utenti; TUI con le stesse due schermate — «dal suo profilo (API, pannello,
    TUI)» e «l'amministratore vede e revoca» della scomposizione — costo: due rotte del pannello
    e sette operazioni della TUI.
24. Ruling: nessuna ADR — nessuna dipendenza nuova, il modello è quello del pezzo 2 — costo: se
    il costo per richiesta (§27) si rivelasse un problema, una cache con invalidazione sul bus
    va decisa con l'utente.
