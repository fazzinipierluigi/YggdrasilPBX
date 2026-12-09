# Utenti e ruoli del tenant, scheletro della v1 (Fase 4, pezzo 1) — spec

Data: 2026-12-08. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 1 — Utenti e ruoli del tenant». Parte da `develop` a `99fac0a`, branch
`feat/phase4-users-roles`. Usa la migrazione degli utenti **3** (`USER_MIGRATIONS`), il seed
delle ACL **9** e la sezione di prova **f4a** (le sezioni 17-21 dello script esistono già: le
prove della Fase 4 si chiamano `f4a`, `f4b`, …).

Le scelte che le fonti e l'utente non fissano sono del progettista: segnate **[scelta mia]** e
raccolte in fondo nel formato `N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Oggi un tenant ha un solo utente vero: quello creato dall'installazione guidata. Gli altri si
creano in MongoDB (Ruling 23 del pezzo 7 della Fase 3) e i ruoli sono i due del seed. La Fase 4
apre il centralino a programmi e persone: applicazioni con permessi granulari (pezzo 2), token
personali (pezzo 10), Web CTI per chi sta alla scrivania (pezzo 11). Tutti presuppongono utenti
veri e ruoli su misura, gestiti senza `mongosh`. Questo pezzo è anche la prima risorsa nuova
della v1, quindi fissa le convenzioni che i pezzi seguenti useranno.

## 2. Obiettivi

1. **Utenti del tenant** da API v1, pannello e TUI: creazione con password temporanea,
   modifica, disattivazione e riattivazione, cancellazione, reimpostazione della password,
   assegnazione dei ruoli.
2. **Cambio della password** da parte dell'utente, obbligatorio al primo accesso dopo una
   creazione o una reimpostazione.
3. **Ruoli personalizzati**: permessi per modulo (`Module` → `Level`), creazione, modifica,
   cancellazione; i ruoli di sistema restano in sola lettura.
4. **Nessuna scalata dei permessi**: nessuno concede più di quello che ha (§6).
5. **Separazione privacy** (decisione dell'utente, scelta a): i permessi che l'amministratore del
   tenant non ha (oggi `PersonalData` e `CallRecordings`) li assegna solo l'amministratore della
   piattaforma.
6. **Recupero**: l'amministratore della piattaforma reimposta la password di un utente del
   tenant e ne assegna i ruoli (per esempio quando l'unico amministratore è bloccato fuori).
7. **Scheletro della v1**: router `/api/v1`, tenant dalla credenziale, corpo d'errore unico,
   paginazione a cursore, OpenAPI generata con `utoipa`, test d'inventario.
8. **Pronto per altre fonti di autenticazione**: il modello dell'utente porta la fonte
   (`local` oggi; LDAP e OIDC in fasi successive, decisione dell'utente).

## 3. Non obiettivi (questo pezzo)

- Token Bearer, applicazioni, limitazione di frequenza per token: pezzo 2.
- LDAP, OIDC, autenticazione a due fattori, criteri di complessità oltre la lunghezza minima,
  scadenza periodica della password, recupero via email: fasi successive o backlog.
- Permesso per la Web CTI: nasce nel pezzo 11 con la Web CTI (decisione dell'utente: «ci deve
  essere un permesso per accedere alla Web CTI»).
- Migrazione nella v1 di rotte esistenti (per esempio `extensions/linkable-users`): pezzi 2, 7, 8.
- Ruoli della piattaforma: la piattaforma resta con amministratori a pieni poteri.

## 4. Anti-obiettivi

- Un amministratore del tenant che arriva, per qualunque strada, a permessi che non ha: creando un
  ruolo, assegnandolo, modificando un utente più potente, reimpostandone la password ed entrando
  come lui, o rendendo permanente un breakglass.
- Un tenant senza nessuno che possa gestire gli utenti per un errore dell'amministratore.
- Un utente disattivato o cancellato che resta dentro con una sessione aperta.
- Password, hash o password temporanee nei log, nell'audit o nelle risposte (la temporanea si
  mostra una sola volta, solo se generata dal server).

## 5. Stato attuale

- `users` (DB del tenant, `crates/yggdrasil-auth/src/user.rs`): `_id` uuid, `display_name`,
  `username` (indice unico), `email` facoltativa, `password_hash` argon2id, `created_at`,
  `cdr_path_view`. Nessun flag di attività, nessuna fonte, nessun obbligo di cambio password.
- `roles` (`yggdrasil-acl/src/role.rs`): `_id` = slug, `name`, `priority` 0-99, `grants`
  (`module`, `level`), `is_system`. `role_assignments`: `_id` = `user_id`, `role_slugs`.
  Permessi effettivi: massimo per modulo fra i ruoli; breakglass = Scrittura ovunque.
- Seed (`yggdrasil-acl/src/seed.rs`, versione 8): `tenant-admin` (Scrittura quasi ovunque,
  `Stato` e `ActiveCalls` Lettura, `PersonalData` e `CallRecordings` Nessuno) e `privacy-admin`
  (solo `PersonalData` e `CallRecordings` Scrittura).
- Primo utente: solo dall'installazione guidata (`setup.rs`, `create_tenant_step`), con
  `tenant-admin`.
- Sessioni (`yggdrasil-auth/src/session.rs`): `{_id: token, subject_id, created_at, expires_at}`,
  24 h, cookie `ygg_session`. Ruoli e breakglass si rileggono a ogni richiesta. La REST non
  controlla che l'utente esista ancora; il pannello sì. Esiste solo `delete_all_sessions` del
  tenant.
- Password: `hash_password` e `verify_password`, minimo 8 caratteri.
- Audit: `services::audit::record(db, user, action, subject)`; piattaforma:
  `platform_audit::record`.
- Nessuna libreria OpenAPI nel `Cargo.lock`.

## 6. Regole di sicurezza

### 6.1 Livelli di chi agisce

I **livelli propri** di chi agisce sono il massimo per modulo fra i suoi ruoli assegnati. Il
breakglass **non** conta: serve a intervenire in emergenza, non a creare permessi permanenti
**[scelta mia]**. La priorità propria è la più alta fra i suoi ruoli.

La guardia di rotta conta il breakglass come Scrittura (come oggi), quindi i servizi di utenti e
ruoli richiedono in più `Users: Scrittura` **propria** per ogni scrittura; chi è dentro solo per
breakglass legge ma non scrive utenti e ruoli **[scelta mia]**.

### 6.2 Concedere

- Un ruolo si crea solo se ogni sua voce ha livello ≤ al livello proprio dello stesso modulo, e
  la sua priorità ≤ alla priorità propria.
- Un ruolo si modifica solo se **sia le voci di prima sia quelle di dopo** (e le due priorità)
  rispettano la stessa regola: così nessuno svuota un ruolo più potente del proprio, per esempio
  quello del responsabile privacy **[scelta mia]**.
- Un ruolo si assegna o si toglie a un utente solo se ogni voce del ruolo è ≤ ai livelli propri.
  Vale anche per i ruoli dati alla creazione dell'utente (`roles` nel `POST`).
- Un ruolo si cancella solo se è personalizzato, se le sue voci sono ≤ ai livelli propri e se
  nessun utente lo ha (altrimenti 409 con l'elenco degli utenti).

### 6.3 Agire su un altro utente

Modificare, disattivare, cancellare, reimpostare la password o cambiare i ruoli di un utente si
può solo se i suoi permessi effettivi (senza breakglass) sono ≤ ai livelli propri in ogni modulo.
Così un amministratore non può reimpostare la password del responsabile della privacy ed entrare
come lui. Su pari e inferiori invece si agisce: un amministratore reimposta una password perché
l'utente l'ha dimenticata o per toglierli l'accesso, e con i suoi permessi non guadagna nulla
entrando come un altro (decisione dell'utente, 2026-12-08). La traccia è l'audit.

### 6.4 Su se stessi

Nessuno disattiva, cancella o cambia i ruoli di se stesso **[scelta mia]**. Cambia la propria
password solo con la vecchia (§7.3), non con la reimpostazione.

### 6.5 Ultimo gestore

Si contano solo gli utenti attivi con `Users: Scrittura` dai propri ruoli (il breakglass non
conta). Vale anche per l'amministratore della piattaforma. Un'operazione che lascerebbe il tenant senza alcun utente attivo con `Users: Scrittura` fallisce
con 409 (`last_user_manager`): disattivazione, cancellazione, cambio di ruoli, modifica di un
ruolo che toglie `Users: Scrittura`.

### 6.6 Piattaforma

L'amministratore della piattaforma non è soggetto a §6.2-§6.4 (§6.5 sì) per l'assegnazione dei ruoli e la
reimpostazione della password: è la strada per i permessi privacy (obiettivo 5) e per il
recupero (obiettivo 6). Può anche creare un utente nel tenant. Può leggere i ruoli del tenant
(§10.3, per scegliere cosa assegnare), ma non modificarli né cancellare utenti: resta un intervento d'emergenza **[scelta mia]**.

## 7. Utenti

### 7.1 Campi

| Campo | Regole |
|---|---|
| `username` | 3-64 caratteri, `[a-z0-9._-]`, inizia con lettera o cifra, unico, **immutabile** |
| `display_name` | 1-100 caratteri, obbligatorio |
| `email` | facoltativa, sintassi controllata, non unica |
| `active` | `true` alla creazione |
| `auth_source` | `{"kind": "local"}` (enum aperto per LDAP e OIDC) |
| `must_change_password` | `true` dopo creazione e reimpostazione |
| `created_at`, `updated_at`, `last_login_at` | gestiti dal server |
| ruoli | elenco di slug (da `role_assignments`, esposto nella risorsa) |
| interno legato | sola lettura nella risorsa (si cambia dall'interno, come oggi) |

`password_hash` non esce mai. Il nome utente non cambia perché è l'identità di accesso e compare
negli audit e nei log **[scelta mia]**.

### 7.2 Password

- Creazione e reimpostazione: chi agisce può scegliere la password temporanea (≥ 8 caratteri)
  oppure farla generare al server (20 caratteri leggibili, mostrata **una volta** nella risposta).
- `must_change_password = true` dopo entrambe; tutte le sessioni dell'utente si chiudono alla
  reimpostazione.
- Con `must_change_password` il login riesce ma la sessione è **limitata**: pannello, TUI e v1
  permettono solo il cambio della password e il logout; il resto risponde 403 con codice
  `password_change_required` (v1) o porta alla pagina del cambio (pannello). Il controllo sta
  nell'autenticazione comune, quindi vale anche per la REST di oggi (`/{tenant}/...`) e per le
  server function `/api/<nome>`: la password temporanea non dà accesso da nessuna strada.
- Il cambio della password resta possibile anche dal pannello e dalla TUI con una server function
  e un'operazione propria, sullo stesso servizio.

### 7.3 Cambio da parte dell'utente

`POST /api/v1/me/password` con `current_password` e `new_password` (≥ 8, diversa dalla vecchia).
Toglie `must_change_password`, chiude le **altre** sessioni dell'utente, tiene quella corrente.
Per un utente con `auth_source` diverso da `local` risponde 409 (preparazione per LDAP e OIDC).

### 7.4 Disattivazione e cancellazione

- Disattivazione: `active = false`, sessioni chiuse, login rifiutato con lo stesso messaggio di
  credenziali errate (nessuna enumerazione). Dati, ruoli e legame all'interno restano.
- Cancellazione: rimuove utente, `role_assignments`, sessioni, `personal_contacts`,
  `personal_settings`; toglie il legame all'interno (`extensions.user_id`) e rigenera la
  configurazione come fa oggi lo scollegamento. Le voci d'audit restano con lo `user_id`.
- **Ogni** richiesta autenticata (REST, v1, pannello, TUI) controlla che l'utente esista e sia
  attivo: chiude il buco odierno della REST.

## 8. Ruoli

- Campi: `slug` (3-40, `[a-z0-9-]`, immutabile, non `tenant-admin` né `privacy-admin`), `name`
  (1-60, unico nel tenant), `description` facoltativa (≤ 200), `priority` (0-99, default 10),
  `grants` (un livello per ogni modulo; i moduli assenti valgono `Nessuno`), `is_system`.
- Ruoli di sistema: si leggono e si assegnano (con §6.2), non si modificano né si cancellano.
- `GET /api/v1/permissions/modules`: catalogo dei moduli e dei livelli, con nome italiano e
  descrizione di ogni modulo, per costruire le interfacce dei ruoli (pannello, TUI e
  integratori). Il catalogo si genera da `Module`, così un modulo nuovo compare da solo.

## 9. RBAC

- Modulo nuovo `Users` («Utenti e ruoli»): `Elenco` vede l'elenco di utenti e ruoli, `Lettura` il
  dettaglio, `Scrittura` crea e modifica. Seed 9: `Scrittura` a `tenant-admin`, `Nessuno` a
  `privacy-admin`.
- Il pezzo 2 decide se le applicazioni stanno sotto `Users` o in un modulo proprio.
- Le rotte `me/*` sono `TenantSelf` (sessione valida, nessun permesso di modulo).

## 10. API v1 (scheletro e risorse)

### 10.1 Scheletro

- Router `/api/v1`, montato accanto ai router di oggi; il prefisso `/api/<nome>` delle server
  function non collide (`v1` non è un nome di server function; un test lo verifica).
- **Ingresso in questo pezzo**: solo la sessione del pannello (cookie `ygg_session`), con il
  controllo d'origine di oggi (`cross_site_headers`) sui metodi che scrivono. Il Bearer arriva
  nel pezzo 2 sullo stesso estrattore.
- **Tenant dalla credenziale**: la sessione appartiene a un tenant (il cookie è emesso per il
  tenant del login). `Yggdrasil-Tenant: <slug>` facoltativo; se presente e diverso, 403
  `tenant_mismatch`. Il tenant deve essere attivo (come `resolve_tenant` oggi).

  Oggi il tenant viene dal percorso `/{tenant}/...` e le sessioni stanno nel DB del tenant:
  senza sapere il tenant non si trova la sessione. Questo pezzo mette lo slug del tenant **nel
  valore del cookie firmato** (`<slug>.<token>`), scritto al login; la v1 legge lo slug dal
  cookie, apre il DB di quel tenant e cerca il token lì. Le rotte di oggi accettano entrambi i
  formati (con il nuovo controllano che lo slug coincida con il percorso). Un cookie vecchio
  (solo token) per la v1 vale 401: basta rifare il login. Il Bearer del pezzo 2 decide il proprio
  modo (per esempio un prefisso o un indice nel DB di controllo) sullo stesso estrattore
  **[scelta mia]**.
- **Errori**: `{"error": {"code": "...", "message": "...", "field": "..."}}` (`field` solo per
  errori di validazione); `code` stabili in inglese (`unauthenticated`, `forbidden`,
  `not_found`, `validation`, `conflict`, `last_user_manager`, `password_change_required`,
  `tenant_mismatch`, …), `message` in italiano. 401 senza sessione, 403 senza permesso.
  Un `ServiceError` si traduce in questo corpo in un solo punto.
- **Collezioni**: `?limit=` (default 50, massimo 200) e `?cursor=`; risposta
  `{"items": [...], "next_cursor": "..." | null}`. Il cursore è opaco (base64url dell'ultima
  chiave di ordinamento). Filtri come query (`q`, `active`, `role`).
- **Scrittura**: `POST` crea (201 con la risorsa), `PATCH` cambia i campi presenti, `PUT` dove si
  sostituisce un insieme (ruoli di un utente, voci di un ruolo), `DELETE` 204.
- **OpenAPI 3.1** con `utoipa` (e `utoipa-axum` se serve), servita a `/api/v1/openapi.json`
  senza autenticazione. Test d'inventario: ogni rotta v1 del router compare nell'OpenAPI e
  viceversa; ogni rotta v1 dichiara il permesso (`PermissionDeclaration` o `SelfRoute`).
- **Identificatori**: gli utenti si indirizzano con lo `user_id` (stringa), i ruoli con lo slug.

### 10.2 Rotte del tenant

| Metodo e percorso | Permesso | Cosa |
|---|---|---|
| `GET /api/v1/users` | Users: Elenco | elenco (filtri `q`, `active`, `role`) |
| `POST /api/v1/users` | Users: Scrittura | crea; `password` facoltativa (altrimenti generata), `roles` facoltativi (§6.2) |
| `GET /api/v1/users/{id}` | Users: Lettura | dettaglio |
| `PATCH /api/v1/users/{id}` | Users: Scrittura | `display_name`, `email`, `active` |
| `DELETE /api/v1/users/{id}` | Users: Scrittura | cancella |
| `PUT /api/v1/users/{id}/roles` | Users: Scrittura | sostituisce i ruoli |
| `POST /api/v1/users/{id}/password-reset` | Users: Scrittura | reimposta |
| `GET /api/v1/roles` | Users: Elenco | elenco |
| `POST /api/v1/roles` | Users: Scrittura | crea |
| `GET /api/v1/roles/{slug}` | Users: Lettura | dettaglio, con il numero di utenti |
| `PATCH /api/v1/roles/{slug}` | Users: Scrittura | `name`, `description`, `priority`, `grants` |
| `DELETE /api/v1/roles/{slug}` | Users: Scrittura | cancella |
| `GET /api/v1/permissions/modules` | Users: Elenco | catalogo dei moduli |
| `GET /api/v1/me` | sessione | utente corrente, ruoli, permessi effettivi, `must_change_password` |
| `POST /api/v1/me/password` | sessione | cambio password (§7.3) |

`GET /api/v1/me` è la prima risorsa che un integratore chiama per capire con chi è entrato. Non
sostituisce il `GET /{tenant}/me` di oggi (impostazioni personali), che migra nel suo pezzo.

### 10.3 Rotte della piattaforma

Solo con la sessione dell'amministratore della piattaforma (`ygg_platform_session`):

| Metodo e percorso | Cosa |
|---|---|
| `GET /api/v1/platform/tenants/{slug}/users` | elenco degli utenti del tenant |
| `POST /api/v1/platform/tenants/{slug}/users` | crea un utente, con `roles` facoltativi |
| `PUT /api/v1/platform/tenants/{slug}/users/{id}/roles` | assegna ruoli, senza §6.2-§6.5 |
| `POST /api/v1/platform/tenants/{slug}/users/{id}/password-reset` | reimposta |
| `GET /api/v1/platform/tenants/{slug}/roles` | elenco dei ruoli (per scegliere cosa assegnare) |

Qui il tenant sta nel percorso perché la piattaforma non appartiene a un tenant. Le voci d'audit
vanno nell'audit della piattaforma **e** in quello del tenant, con l'attore della piattaforma.

## 11. Pannello web (solo componenti e blocchi rust-ui, a tutta larghezza)

- **Utenti** (menu del tenant, con `Users: Elenco`): tabella con nome, utente, email, ruoli,
  stato, interno legato, ultimo accesso; ricerca; azioni su riga secondo §6 (le azioni non
  permesse non compaiono). Scheda di creazione e modifica; dialogo della password temporanea
  mostrata una volta, con copia.
- **Ruoli**: tabella con nome, sistema sì o no, numero di utenti; editor con una riga per modulo
  (nome, descrizione, scelta del livello), livelli sopra i propri disabilitati con spiegazione.
- **Profilo**: «Cambia password».
- **Cambio obbligatorio**: dopo il login con `must_change_password` il pannello porta solo alla
  pagina del cambio.
- **Piattaforma**: nella pagina del tenant, sezione «Utenti» con elenco, creazione,
  reimpostazione della password e assegnazione dei ruoli.

Il pannello usa server function sui servizi, come oggi, non la v1 (decisione 3 della
scomposizione).

## 12. TUI

Stesse funzioni del pannello, con le stesse regole: schermate «Utenti» e «Ruoli» del tenant,
cambio della password propria (anche obbligatorio dopo il login), sezione utenti nella pagina del
tenant della piattaforma. Operazioni nuove in `protocol.rs` (aggiornare il conteggio del test
`op_name_is_the_wire_tag_for_every_variant`).

## 13. Servizi

Un modulo `services::users` e uno `services::roles` portano tutte le regole (§6-§8); v1, pannello
e TUI li chiamano. I controlli di §6 stanno nei servizi, non negli handler, così valgono per ogni
superficie.

## 14. Audit

Azioni del tenant, con i nomi effettivamente usati: `user.create`, `user.update`,
`user.disable`, `user.enable`, `user.delete`, `user.roles`, `user.password_reset`,
`user.password_change`, `role.create`, `role.update`, `role.delete`. Soggetto: username o slug;
per `user.create` e `user.roles` anche i ruoli (`<utente>: <prima> → <dopo>`, con `nessuno` se
vuoto; alla creazione il prima è `nessuno`), per i ruoli le voci anche il prima e dopo dei
livelli. Le stesse azioni nell'audit della piattaforma come `tenant_user.create`,
`tenant_user.roles` e `tenant_user.password_reset`, con soggetto `<slug>/<soggetto>`. Mai
password né hash.

## 15. Modello dati e migrazioni

- `USER_MIGRATIONS` versione 3: per ogni utente esistente `active: true`,
  `auth_source: {kind: "local"}`, `must_change_password: false`, `updated_at = created_at`.
- Cookie di sessione nel formato `<slug>.<token>` (§10.1); nessuna migrazione: le sessioni
  vecchie scadono in 24 h.
- `roles`: campo `description` facoltativo; indice unico su `name` nella stessa migrazione degli
  utenti o nel seed 9 (a chi costruisce, purché le due sequenze restino indipendenti).
- Seed ACL 9: modulo `Users` (§9).
- Backup: `users`, `roles`, `role_assignments` sono già nel catalogo; verificare che i campi
  nuovi viaggino e che il ripristino di un tenant mantenga `must_change_password`.

## 16. Installazione guidata

Il primo utente nasce con `must_change_password = false` (ha scelto lui la password) e
`tenant-admin`. Nessun altro cambio.

## 17. Prova end-to-end: sezione f4a

Su debian-12 e alpine-3.22, con la sessione dell'amministratore del tenant e `curl` sulla v1:
1. `GET /api/v1/openapi.json` senza sessione: 200, contiene tutte le rotte di §10.
2. Senza sessione: 401 con il corpo d'errore unico; `Yggdrasil-Tenant` sbagliato: 403
   `tenant_mismatch`.
3. Crea un ruolo «Centralinista» (Extensions: Lettura, Contacts: Scrittura); un ruolo con
   `PersonalData: Lettura`: 403 (scalata).
4. Crea l'utente `operatore` con password generata e il ruolo; login di `operatore`: solo il
   cambio password è permesso (403 `password_change_required` altrove); cambio; poi può leggere
   gli interni e non scriverli (403).
5. Paginazione: con `limit=1` il cursore porta a tutti gli utenti senza ripetizioni.
6. Disattivazione di `operatore`: la sua sessione aperta riceve 401 subito; il login fallisce;
   riattivazione e login di nuovo possibile.
7. L'amministratore non può disattivare se stesso né lasciare il tenant senza gestori (409
   `last_user_manager`).
8. Piattaforma: assegna `privacy-admin` a un utente nuovo; l'amministratore del tenant non può
   più modificarlo né reimpostarne la password (403); la piattaforma reimposta la password
   dell'amministratore del tenant, la sessione vecchia dell'amministratore cade.
9. Cancellazione di un utente legato a un interno: legame tolto, `extensions.conf` coerente,
   contatti personali spariti.
10. Audit: tutte le azioni presenti, nessuna password nel log del servizio né nell'audit.
11. TUI: elenco utenti e ruoli con lo stesso esito di permessi.

Adattamenti fatti nella prova: nel caso 7 chi agisce con `Users: Scrittura` propria è lui stesso
un gestore e su di sé riceve 403, quindi il 409 `last_user_manager` si prova con la piattaforma
(§6.5 vale anche per lei) sul tenant beta; nel caso 8 la password reimpostata dell'utente è
scelta e poi rimessa a quella delle sezioni successive.

## 18. Documenti

README (utenti, ruoli, regole di concessione, recupero dalla piattaforma), packaging/README
(sezione f4a), JOURNAL, STATE, roadmap (eccezione «utenti oltre al primo in MongoDB» chiusa),
spec di scomposizione (nome delle sezioni `f4a`…).

## 19. Lasciato a chi costruisce

Disposizione dei moduli del codice, forma esatta delle strutture Rust, uso di `utoipa-axum` o
registrazione manuale dei percorsi, testi esatti dell'interfaccia, algoritmo di generazione della
password (purché da un generatore crittografico).

## 20. Scelte prese in autonomia

1. Ruling: il breakglass non conta per concedere permessi — renderebbe permanente un accesso
   d'emergenza — costo: chi è in breakglass deve chiedere alla piattaforma per assegnare.
2. Ruling: nessuno disattiva, cancella o cambia i propri ruoli — evita di chiudersi fuori e di
   togliersi i segni di un'azione — costo: serve un secondo gestore per farlo.
3. Ruling: nome utente immutabile — è l'identità negli audit e nei log — costo: per cambiarlo si
   crea un utente nuovo.
4. Ruling: la piattaforma assegna ruoli e reimposta password senza le regole di concessione, ma
   non cancella utenti né modifica ruoli del tenant — è la strada per la privacy (scelta a
   dell'utente) e per il recupero, non una seconda amministrazione — costo: un tenant che vuole
   ruoli privacy personalizzati li crea chi ha già quei permessi.
5. Ruling: password temporanea scelta o generata, con cambio obbligatorio — senza email il
   server non può spedire un link — costo: la temporanea passa a voce o per altro canale.
6. Ruling: slug del tenant nel valore del cookie firmato, cookie vecchi rifiutati dalla v1 — le
   sessioni stanno nel DB del tenant, quindi il tenant va saputo prima di cercarle; un indice nel
   DB di controllo duplicherebbe ogni sessione — costo: un login in più dopo l'aggiornamento.
7. Ruling: `GET /api/v1/me` nella v1 subito — è il primo endpoint utile a ogni integratore —
   costo nullo.
8. Ruling: catalogo dei moduli come endpoint — pannello, TUI e integratori costruiscono i ruoli
   senza una lista copiata a mano — costo: un endpoint in più da tenere nell'OpenAPI.
9. Ruling: prove della Fase 4 in sezioni `f4a`, `f4b`, … — le sezioni 17-21 esistono già — costo
   nullo.
10. Ruling: per modificare un ruolo contano le voci di prima e di dopo — altrimenti si svuota un
    ruolo più potente senza toccarne i titolari — costo: un ruolo creato dalla piattaforma con
    permessi privacy lo modifica solo chi li ha.
11. Ruling: scritture su utenti e ruoli solo con `Users: Scrittura` propria, mai da breakglass —
    coerente con il Ruling 1 — costo: in emergenza si passa dalla piattaforma.
12. Ruling: la regola dell'ultimo gestore vale anche per la piattaforma — il recupero non deve
    poter creare un nuovo blocco — costo: per togliere l'ultimo gestore se ne nomina prima un
    altro.
13. Ruling: la sessione limitata vale su ogni superficie, REST di oggi compresa — altrimenti la
    password temporanea darebbe accesso pieno con `curl` — costo nullo.
14. Ruling (confermato dall'utente): §6.3 con ≤, anche fra pari — la reimpostazione serve a chi
    ha dimenticato la password o a togliere l'accesso, e non dà permessi nuovi — costo: le azioni
    fatte entrando come un altro si ricostruiscono dall'audit della reimpostazione.
