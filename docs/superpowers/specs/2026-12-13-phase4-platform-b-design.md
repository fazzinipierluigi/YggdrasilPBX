# Migrazione della piattaforma, parte b (Fase 4, pezzo 8b) — spec

Data: 2026-12-13. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 8 — Migrazione della piattaforma e del provisioning» (con le note del 2026-12-12 e del
2026-12-13), le «Convenzioni della v1» e le «Regole comuni a tutti i pezzi». Perimetro e
requisiti vincolanti: §28 della spec di 8a
(`docs/superpowers/specs/2026-12-12-phase4-platform-a-design.md`), che questa spec non cambia.
Modello di forma e regole: la spec di 8a e quelle di 7a e 7b, di cui questa riprende regole e
mappatura degli errori senza ripeterle dove non cambiano. Parte da `develop` dopo il merge di 8a
(`6baf9b3`, HEAD `eb14d54`) e i commit di questa spec e del suo piano; branch
`feat/phase4-platform-b`. Sezione di prova nuova **f4j**. Nessuna migrazione di dati, nessun seed
delle ACL, nessun modulo RBAC nuovo, nessuna ADR.

Conteggio (§20): 21 rotte vecchie (20 tolte, 1 resta rotta interna del pannello), 28 rotte v1
nuove (26 della piattaforma e 2 della pagina della documentazione). Sotto la soglia di un piano
(~45 rotte, ~9 task): **il pezzo 8b non si divide** (Ruling 1). Il piano ha 8 task (§31).

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta del redattore]** e raccolte in fondo (§34) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Dopo 8a la REST del tenant non esiste più, ma la piattaforma ha ancora tre file di REST nati per
il pannello e le prove: sicurezza, backup e SIP TLS. Hanno i difetti che la v1 ha tolto altrove:
`PUT` che riaprono in silenzio (un `PUT /platform/security/access` senza `sip` rimette `sip:
"tutti"`), date in secondi Unix, campi in italiano (`impostazioni`, `esegui`, `nome`,
`backup_di_sicurezza`, `web_piattaforma`), tre forme di errore (testo semplice, `{"message",
"references"}`, il corpo vuoto del 403 di `require_client_addr`), elenchi senza paginazione,
messaggi che portano il testo di MongoDB o di `age`, nessuna descrizione OpenAPI. Il router vecchio
non si può cancellare finché quei file esistono, e l'uscita della fase (punto 3) chiede che la REST
di oggi non esista più.

Manca anche la pagina che la scomposizione e l'utente vogliono per chi integra: la descrizione
OpenAPI c'è (`/api/v1/openapi.json`), ma per leggerla serve uno strumento esterno.

Alla fine di 8b un amministratore della piattaforma, dopo il login, aggiunge una rete fidata,
blocca un IP, legge gli eventi del rilevamento, cambia una regola, lancia un backup e lo scarica,
ripristina un tenant e accende il SIP cifrato, tutto con `curl` sulla v1, in JSON, con l'OpenAPI e
l'audit; uno sviluppatore apre `https://<host>/api/v1/docs`, legge la documentazione interattiva
della v1 servita dal binario stesso e prova una chiamata con il suo token, senza che la sessione
del pannello entri nella prova. `app.rs` monta solo la v1, il pannello, le sue rotte interne, il
login, `/healthz` e il router pubblico dei telefoni.

## 2. Obiettivi

1. **Rotte v1** per sicurezza (§8), backup (§9) e SIP TLS (§10) sotto `/api/v1/platform/…`, con
   le convenzioni della scomposizione, le regole del §6 della spec di 7a e del §7 della spec di
   8a, e le precisazioni del §7.
2. **Pagina della documentazione** `GET /api/v1/docs` con Scalar self-hosted e tutti i requisiti
   del §28.3 di 8a (§11).
3. **OpenAPI**: ogni rotta nuova della piattaforma con `#[utoipa::path]`, schemi con tipi v1
   propri dove i tipi del servizio non vanno (§7), 400, 401, 403, 404, 409, 422, 500, 503 e 507
   documentati dove possono accadere; le rotte della pagina come eccezioni dichiarate (§21).
4. **Ingresso** solo con la sessione della piattaforma (`V1Platform`, una `PlatformRoute` per
   rotta), test 401 col Bearer e con la sessione di un tenant per ogni rotta; scritture senza
   `ClientAddr` 403 `forbidden` (`V1Platform::ctx_for_write`).
5. **Audit** di ogni scrittura con l'amministratore e l'IP: le voci di oggi di `platform_audit`
   (`security.*`, `backup.*`, `sip_tls.*`), mai la chiave di recupero, un PEM o un testo di
   libreria (§18).
6. **Router vecchio cancellato** (§13): via `security/rest.rs`, `backup/rest.rs`,
   `sip_tls/rest.rs`; `app.rs` come nel §28.2 di 8a; un test d'inventario che prova assenti le
   187 rotte tolte dai pezzi 7a, 7b, 8a e 8b (71 + 60 + 36 + 20).
7. **Firewall HTTP**: `/api/v1/platform/…` conta come «web della piattaforma», come
   `/platform/…` (§14).
8. **Verifiche convertite**: test Rust (§23) e sezioni end-to-end (§24); prova nuova **f4j** su
   debian-12 e alpine-3.22 (§25).

## 3. Non obiettivi (questo pezzo)

- Chiave di recupero dei backup (lettura e conferma «salvata»): resta solo nel pannello, come
  oggi (`reveal_key`, `mark_key_saved`); nessuna rotta v1 (Ruling 13).
- Ripristino completo della piattaforma (`backup.restore.full`): oggi è solo da riga di comando
  (`yggdrasil backup restore`), resta lì.
- Caricamento di un certificato del SIP cifrato da API: oggi la coppia arriva da `config.toml` o
  da `direct_tls`, nessuna REST la carica; resta così.
- Approvazione dei trunk per IP e gestione dei tenant della piattaforma: fuori (Ruling 3 di 8a,
  backlog della Fase 11).
- Rotte pubbliche dei telefoni (`/_prov/…`), login e logout, `/healthz`, pagine e server function
  del pannello, canale della TUI: invariati.
- Pannello e TUI: invariati, salvo un link alla pagina della documentazione (§16) e due
  spostamenti di codice interno (§13.2).
- Compressione del bundle di Scalar (gzip o brotli precompressi): backlog (Ruling 25).
- Le voci del backlog della Fase 11 lasciate da 7a, 7b e 8a: valgono anche per 8b e restano nel
  backlog, salvo dove detto (403 nelle letture della piattaforma: §21).

## 4. Anti-obiettivi

- Una rotta vecchia che risponde ancora come API dopo il merge (salvo il download del §12, solo
  con la sessione della piattaforma), una rotta v1 senza `PlatformRoute`, senza descrizione
  OpenAPI o senza test 401.
- Un `PATCH` che cambia un campo assente: accesso ai servizi, regole, impostazioni dei backup.
  In particolare un `PATCH` dell'accesso che riapre un servizio non nominato.
- Un salvataggio della sicurezza dalla v1 che chiude fuori l'IP della richiesta (il controllo
  anti-chiusura resta del servizio, con l'IP del `ClientAddr`).
- La chiave di recupero, un PEM, una password, un token o il contenuto di un backup in una
  risposta JSON, in un log, in un'audit, in un `Debug`.
- Un messaggio d'errore della v1 che riporta il testo di MongoDB, di `age`, di un errore di I/O o
  di un'altra libreria: il dettaglio va nel log (§17).
- Una pagina della documentazione che carica qualcosa da fuori (CDN, font, proxy, telemetria),
  che manda il cookie del pannello in una prova, che salva il token nel browser, o con uno script
  in linea con dati della richiesta.
- Un test o una sezione end-to-end convertiti che controllano meno di prima.
- Il pannello che smette di scaricare un backup.

## 5. Stato attuale

- **v1 dopo 8a**: `api_v1/` con `V1_ROUTES` e i diciannove moduli uniti da `all_routes()` e
  `openapi()`; `V1Platform` (solo cookie `ygg_platform_session`, Bearer rifiutato, controllo
  d'origine) con `ctx_for_write(client)` che dà `services::security::PlatformCtx` o 403;
  macro `platform!`; `PanelRoute` con il test `every_panel_route_exists_and_refuses_bearer` che
  conosce anche `/platform/…`; `PublicRoute` per `GET /api/v1/openapi.json`; mappatura comune con
  `rows`, `insufficient_storage` e `RenderBusy` 503.
- **REST di oggi** che resta (ricognizione completa nell'allegato A, rifatta sul codice il
  2026-12-13): 21 rotte in tre file, tutte con `authenticate_platform_admin` e
  `require_client_addr`, nessuna `PermissionDeclaration`:

  | File | Rotte | Funzioni del servizio |
  |---|---|---|
  | `security/rest.rs` | 12 | `services::security` |
  | `backup/rest.rs` | 6 | `services::backup` |
  | `sip_tls/rest.rs` | 3 | `services::sip_tls` |

- **Codice che dipende dai tre file**: `security::rest::require_client_addr` è usato anche da
  `backup/rest.rs`, `sip_tls/rest.rs` e `panel_files::platform_router`;
  `security::rest::outcome_name` è usato da `ui_security.rs` (pagina degli eventi). I test
  `security_api.rs`, `backup_api.rs`, `sip_tls_api.rs` e `ui_backup.rs` montano i router vecchi
  a mano.
- **Il pannello apre dal browser una di queste rotte**: `GET /platform/backup/file/{nome}` (link
  «Scarica», `yggdrasil-ui/src/pages/backup.rs:706`). Tutto il resto del pannello e la TUI passano
  per server function e `services::*` (verificato il 2026-12-13: nessun altro percorso
  `/platform/security`, `/platform/backup` o `/platform/sip-tls` nel codice di `yggdrasil-ui` e
  `yggdrasil-tui`, salvo commenti).
- **Errori di oggi**: `ServiceError` con il suo `IntoResponse` (testo semplice) per sicurezza e
  backup; `SipTlsServiceError` con il suo (testo, o `{"message", "references"}` per il 409 dei
  riferimenti); 403 senza corpo senza `ClientAddr`; 400 per un nome di backup non valido.
  `from_backup_error` e `from_restore_error` mettono in `ServiceError::Failed` testi con l'errore
  di MongoDB, di I/O o di `age` (`{0}`); il pannello e la TUI non li mostrano mai
  (`yggdrasil_ui::backup::failure_message` li riduce a testi fissi), la REST di oggi sì.
- **Firewall HTTP** (`security/firewall.rs`, `service_of`): `/platform/…`, `/setup/…` e
  `/api/platform_*` sono «web della piattaforma», tutto il resto (compreso `/api/v1/platform/…`)
  «web del tenant». Con `web_piattaforma: solo_fidate` le rotte v1 della piattaforma restano
  raggiungibili da una rete che il pannello della piattaforma rifiuta.
- **Nessuna `Content-Security-Policy`** nel prodotto oggi; il tema del pannello sta in
  `style/theme.css` (`:root` e `.dark`, variabili `--background`, `--foreground`, `--primary`,
  `--muted`, `--border`, `--radius`, `--font-sans` e le altre), il font Inter è servito dal
  binario sotto `/fonts/`, la scelta chiaro/scuro sta in `localStorage["yggdrasil-tema"]`
  (`yggdrasil_ui::theme_toggle`).
- **Test Rust** (asserzioni, `grep -c assert`, 2026-12-13): `security_api.rs` 155,
  `backup_api.rs` 124, `sip_tls_api.rs` 145, `ui_backup.rs` 68.
- **End-to-end**: righe di `packaging/test/in-container-test.sh` con percorsi di 8b (grep del
  2026-12-13, commenti e testi dei `check` compresi): 16m 30, 16n 15, 16o 6, 16q 2, 16r 22, 16s 13,
  16t 4, 16u 4, 16v 8, f4b 2, f4i 2 (108 righe; la f4i è nata dopo il conteggio del §28.1 di 8a).
  Aiuti con percorsi di 8b definiti nelle sezioni: `sec_send`, `sec_add_network`,
  `sec_remove_network` (16m, usati da 16o, 16s, 16v, f4i), `bk_send` (16n, usato da 16q, 16t,
  16u) e quelli che il Task 1 trova.
- **Ambiente**: kernel 7.3.5 con i moduli del 7.3.8 (`nft_redir` non si carica): la 16s non gira
  finché la macchina non riparte (§24.3).

## 6. Divisione

Nessuna (Ruling 1): 28 rotte v1, 21 vecchie, 8 task. Il pezzo resta sotto le soglie anche con le
tre rotte `GET` nuove che completano le risorse (§8, §9).

## 7. Regole comuni

Valgono le regole del §6 della spec di 7a, del §6 di 7b e del §7 di 8a, con queste precisazioni:

- **Ingresso**: estrattore `V1Platform`; una `platform!` per rotta; nessun 429 (nessun Bearer).
  Le scritture costruiscono il `PlatformCtx` con `V1Platform::ctx_for_write` (403 `forbidden`
  senza `ClientAddr`, come oggi). Le letture non vogliono `ClientAddr`; il download di un backup
  scrive l'audit con l'IP se c'è (come oggi).
- **Nomi** in inglese per percorsi e campi; i valori del dominio restano come sono (`fidata`,
  `bloccata`, `tutti`, `solo_fidate`, `sip`, `web`, `pianificato`, `manuale`,
  `prima_del_ripristino`, gli esiti del rilevamento `contato`, `ignorato_fidato`, …) (regola 6.1
  di 7a, §28.2 di 8a).
- **Date** RFC 3339 in UTC (blocchi, eventi, backup, esiti).
- **Tipi v1 propri** dove il tipo del servizio ha nomi italiani, date in secondi o un formato di
  salvataggio (`ServiceAccess` serializza `web_piattaforma` anche in MongoDB): `NetworkView`,
  `AccessView`, `BanView`, `SecurityEventView`, `RulesView`, `CheckReport`, `BackupStatusView`,
  `BackupSettingsView`, `BackupFileView`, `BackupRunView`, `RestoreView`. Entrano come sono, con
  `ToSchema`, i tipi che vanno già bene: `RuleSettings`, `CheckResult` e `SipTlsStatus` con
  `ActiveCertView`, `LastErrorView`, `TenantTlsUse` (nomi inglesi, date RFC 3339, nessun segreto;
  il Task 1 lo verifica campo per campo) **[scelta del redattore]**.
- **`PATCH` dove oggi c'è un `PUT` che sostituisce** (accesso, regole, impostazioni dei backup,
  SIP TLS): campo assente resta, `{}` 422, `deny_unknown_fields`. Gli oggetti annidati delle
  regole (`sip_password`, …) si sostituiscono interi (regola 6.2 di 7a).
- **Valori del dominio letti come stringa** nei corpi e nei filtri (`zone`, `scope`, i quattro
  campi dell'accesso, `kind`, `history`, `source`, `outcome`), così un valore sconosciuto dà 422
  sul campo con un testo nostro e non l'errore di serde (convenzione dei filtri enum di 8a)
  **[scelta del redattore]**.
- **Elenchi** paginati con `paginate` in memoria (Ruling 6 di 7a), salvo gli eventi (§8.4).
- **Identificatori nel percorso**: la rete come CIDR con `/` codificato `%2F` (come oggi; una rete
  illeggibile è 404, come un MAC illeggibile in 8a); il blocco con l'id esadecimale di oggi
  (illeggibile 404); il backup con il nome del file (nome non valido 422 `validation` su `name`,
  §17).

## 8. Sicurezza (`/api/v1/platform/security/…`)

| Rotta di oggi | Rotta v1 |
|---|---|
| `GET /platform/security/networks` | `GET /api/v1/platform/security/networks` |
| `POST /platform/security/networks` | `POST /api/v1/platform/security/networks` |
| — | `GET /api/v1/platform/security/networks/{network}` (nuova) |
| `DELETE /platform/security/networks/{network}` | `DELETE /api/v1/platform/security/networks/{network}` |
| `GET /platform/security/access` | `GET /api/v1/platform/security/access` |
| `PUT /platform/security/access` | `PATCH /api/v1/platform/security/access` |
| `GET /platform/security/bans` | `GET /api/v1/platform/security/bans` |
| `POST /platform/security/bans` | `POST /api/v1/platform/security/bans` |
| — | `GET /api/v1/platform/security/bans/{id}` (nuova) |
| `DELETE /platform/security/bans/{id}` | `DELETE /api/v1/platform/security/bans/{id}` |
| `GET /platform/security/events` | `GET /api/v1/platform/security/events` |
| `GET /platform/security/settings` | `GET /api/v1/platform/security/rules` |
| `PUT /platform/security/settings` | `PATCH /api/v1/platform/security/rules` |
| `GET /platform/security/check` | `GET /api/v1/platform/security/check` |

### 8.1 Reti

- **Elenco**: una collezione sola di `NetworkView` `{network, zone, note, implicit, reason}`:
  prima le reti salvate nell'ordine di oggi (`implicit: false`, `reason: null`), poi le zone
  implicite (`implicit: true`, `zone: "fidata"`, `note: null`, `reason` il testo di oggi:
  loopback, host dei trunk approvati) **[scelta del redattore]**. Filtri `zone` e `implicit`
  (`true`/`false`, altro 422 sul campo).
- **`POST`** `{network, zone, note?}` → 201 con la `NetworkView`. CIDR illeggibile 422 su
  `network`; rete già in elenco 409 `duplicate` su `network`; elenco pieno 409 `limit_reached`;
  nota troppo lunga 422 su `note`; anti-chiusura 409 `conflict` (§17). Una nota vuota vale
  assente, come oggi.
- **`GET …/{network}`** (nuova, completa la risorsa che ha `DELETE`, Ruling 11 di 8a): la
  `NetworkView`, anche di una zona implicita; 404 se non c'è.
- **`DELETE …/{network}`** 204; 404 se la rete non è fra quelle salvate (anche per una zona
  implicita, che non si toglie); anti-chiusura 409.
- Nessun `PATCH` della rete: oggi non c'è; per cambiare zona o nota si toglie e si rimette
  (backlog della Fase 11) **[scelta del redattore]**.

### 8.2 Accesso ai servizi

`AccessView` `{sip, web_tenant, web_platform, provisioning}` con `"tutti"` o `"solo_fidate"`.
`PATCH` con i campi presenti; oggi i tre campi assenti del `PUT` tornano a `"tutti"` (solo
`provisioning` resta): nella v1 ogni campo assente resta. Servizio nuovo `security::patch_access`
che legge, unisce e chiama `set_access` una volta (anti-chiusura e audit `security.access.set`
come oggi). 200 con la vista riletta.

### 8.3 Blocchi

- **`BanView`**: `id` (esadecimale di oggi), `ip`, `rule`, `scope`, `started_at`, `ends_at`
  (RFC 3339, al posto di `start` e `end` in secondi), `repeat_count` (oggi `recidive`),
  `created_by` (oggi `by`: l'amministratore di un blocco manuale, `null` per il rilevamento),
  `active` (calcolato: `ends_at` nel futuro) **[scelta del redattore]**.
- **Elenco**: dal più recente, come oggi; filtri `history` (`true`: anche i blocchi finiti degli
  ultimi 30 giorni, come oggi; altro valore 422) e `scope`.
- **`POST`** `{ip, duration_s, scope?}` (predefinito `tutti`) → 201 con la vista. IP non valido
  422 su `ip`; IP fidato 422 su `ip` (oggi il campo `ip_trusted` del servizio: la v1 lo riscrive
  in `ip`, il messaggio dice perché); durata fuori da 60 s - 30 giorni 422 su `duration_s`;
  anti-chiusura 409.
- **`GET …/{id}`** (nuova): la vista, anche di un blocco finito degli ultimi 30 giorni; 404
  altrimenti. Funzione nuova `security::ban(state, id)` sulla collezione di oggi.
- **`DELETE …/{id}`** 204 (toglie il blocco attivo, audit `security.ban.remove`); 404 se non c'è o
  è già finito, come oggi.

### 8.4 Eventi del rilevamento

`SecurityEventView` `{seq, at, source, rule, ip, outcome, detail}`: `at` RFC 3339 (oggi secondi);
`outcome` con i nomi di oggi (`contato`, `ignorato_fidato`, `ignorato_spento`, `ignorato_acl`,
`ricordato`, `blocco`); mai un AccountID né un token (come oggi). Dal più recente. Filtri
`source`, `outcome`, `ip` (uguaglianza).

Gli eventi stanno in un anello in memoria (al più 500) che cambia di continuo: un cursore sulla
posizione salterebbe o ripeterebbe voci. Il rilevatore dà a ogni evento un numero crescente `seq`
(`u64`, in memoria, riparte con il processo) e il cursore è il `seq` dell'ultimo evento della
pagina: la pagina dopo ha gli eventi con `seq` minore **[scelta del redattore]**. Un cursore con un
`seq` uscito dall'anello dà la pagina vuota.

### 8.5 Regole

`RulesView` `{sip_password, sip_scan, web_login, prov_scan, ban_base_s, ban_max_s,
repeat_memory_s}` (oggi `recidive_s`), ogni regola un `RuleSettings` `{enabled, threshold,
window_min}`. Percorso `…/rules` invece di `…/settings`: è ciò che il servizio (`RulesInput`),
l'audit (soggetto `regole`) e il pannello chiamano così, e le impostazioni della sicurezza sono
anche reti e accesso **[scelta del redattore]**. `PATCH` con i campi presenti (oggi tutti
obbligatori salvo `prov_scan`), regole intere; servizio nuovo `security::patch_settings` sopra
`set_settings`. Errori sul campo che li causa: soglia o finestra fuori limite su
`<regola>.threshold` o `<regola>.window_min`, durate su `ban_base_s`, `ban_max_s`,
`repeat_memory_s`, base sopra il massimo su `ban_base_s` (il Task 1 mappa ogni variante di
`SecurityError`).

### 8.6 Controllo

`GET …/check` → `CheckReport` `{checks: [CheckResult]}` con `CheckResult` di oggi (`id`, `level`,
`title`, `remedy`), nell'ordine di oggi. Non è una collezione (nessun id da leggere, poche voci
fisse): un oggetto, senza paginazione **[scelta del redattore]**. Configurazione del servizio non
disponibile 503 `unavailable` (mappatura comune di `Unavailable`).

## 9. Backup e ripristino (`/api/v1/platform/backup…`)

| Rotta di oggi | Rotta v1 |
|---|---|
| `GET /platform/backup` | `GET /api/v1/platform/backup` (stato) e `GET /api/v1/platform/backup/files` (file) |
| — | `GET /api/v1/platform/backup/settings` (nuova) |
| `PUT /platform/backup/impostazioni` | `PATCH /api/v1/platform/backup/settings` |
| `POST /platform/backup/esegui` | `POST /api/v1/platform/backup/run` |
| — | `GET /api/v1/platform/backup/files/{name}` (nuova) |
| `GET /platform/backup/file/{nome}` | `GET /api/v1/platform/backup/files/{name}/file`; la vecchia resta rotta del pannello (§12) |
| `DELETE /platform/backup/file/{nome}` | `DELETE /api/v1/platform/backup/files/{name}` |
| `POST /platform/backup/file/{nome}/ripristina` | `POST /api/v1/platform/backup/files/{name}/restore` |

- **Stato** `BackupStatusView` `{recovery_key_saved, last_run, next_run_at, disabled}`;
  `last_run` = `{started_at, succeeded, duration_ms, size, file, error}` (oggi `ultimo_esito` con
  `at`, `riuscito`, `durata_ms`, `dimensione`, `file`, `errore`); `error` passa per
  `yggdrasil_ui::backup::failure_message` (lo stesso testo del pannello, mai il testo della
  libreria) **[scelta del redattore]**. Impostazioni e file non stanno nello stato: hanno le loro
  rotte (un elenco a pagine non porta totali, precedente `firmware-storage` di 8a). Backup non
  disponibili (contesto non costruito) 503 `unavailable`.
- **Impostazioni** `BackupSettingsView` `{scheduled, time, keep, include_voicemail}` (oggi
  `pianificato`, `ora`, `conserva`, `includi_segreterie`). `GET` nuovo (la risorsa che il `PATCH`
  cambia); `PATCH` con i campi presenti, oggi il `PUT` rimette i predefiniti dei campi assenti
  (`#[serde(default)]`); servizio nuovo `backup::patch_settings` sopra `save_settings`; `time`
  non `HH:MM` 422 su `time`, `keep` fuori da 1-90 422 su `keep` (la v1 traduce i campi `ora` e
  `conserva` del servizio). 200 con la vista; audit `backup.settings`.
- **Esecuzione** `POST …/run`, nessun corpo (un corpo non vuoto 422) → 202 `BackupRunView`
  `{name}` con `Location: /api/v1/platform/backup/files/{name}`; il backup gira in un task come
  oggi; backup o ripristino in corso 409 `conflict`; audit `backup.run`.
- **File** `BackupFileView` `{name, kind, created_at, size, version, tenants, includes_voicemail,
  readable}` (oggi `nome`, `tipo`, `creato`, `dimensione`, `versione`, `tenants`, `segreterie`,
  `leggibile`); `kind` con i valori di oggi (`pianificato`, `manuale`, `prima_del_ripristino`) o
  `null` per un file illeggibile. Elenco dal più recente, come oggi; filtro `kind`. `GET
  …/files/{name}` (nuova) la vista o 404. Un backup appena avviato compare quando il file è
  scritto (come oggi).
- **Download** `GET …/files/{name}/file`: corpo in streaming, `application/octet-stream`,
  `Content-Length`, `Content-Disposition: attachment; filename="<name>"`, `Cache-Control:
  no-store`, come oggi; audit `backup.download`. Percorso `…/file` come i file audio di 7b
  (`/api/v1/sounds/{name}/file`).
- **`DELETE …/files/{name}`** 204; 404 se non c'è; 409 se un backup o un ripristino è in corso;
  audit `backup.delete`.
- **Ripristino** `POST …/files/{name}/restore` `{tenant}` → 200 `RestoreView` `{tenant, name,
  safety_backup, warnings}` (oggi `nome`, `backup_di_sicurezza`, `avvisi`). La richiesta resta
  aperta per tutto il ripristino, come oggi; il ripristino gira in un task e arriva in fondo (o
  torna indietro) anche se il client chiude. Errori nel §17.

## 10. SIP TLS (`/api/v1/platform/sip-tls`)

| Rotta di oggi | Rotta v1 |
|---|---|
| `GET /platform/sip-tls` | `GET /api/v1/platform/sip-tls` |
| `PUT /platform/sip-tls` | `PATCH /api/v1/platform/sip-tls` |
| `POST /platform/sip-tls/reload` | `POST /api/v1/platform/sip-tls/reload` |

- **Risorsa** `SipTlsStatus` di oggi (`enabled`, `source`, `active`, `last_error`, `next_check`,
  `ca_bundle`, `references`, `updated_at`, `updated_by`, `restart_pending`), mai la chiave né il
  PEM.
- **`PATCH`** `{"enabled": bool, "confirm_restart"?: bool}`: `enabled` è il solo campo
  modificabile, quindi obbligatorio (`{}` o il solo `confirm_restart` 422 su `enabled`);
  `confirm_restart` (oggi `restart`) è la conferma del riavvio di Asterisk che lo spegnimento
  chiede, non un campo della risorsa, ed è documentato così nell'OpenAPI **[scelta del
  redattore]**. Comportamento del servizio `set_enabled` invariato (accensione già accesa:
  rigenera e ricarica di nuovo; spegnimento già spento: niente, salvo un riavvio da rifare). 200
  con lo stato; audit `sip_tls.enable` o `sip_tls.disable`.
- **Ricarica** `POST …/reload`, nessun corpo → 200 con lo stato; audit `sip_tls.reload` solo se
  riesce, come oggi.
- **Errori** (oggi `SipTlsServiceError` con il suo corpo):

  | Caso | Stato e codice |
  |---|---|
  | Nessuna fonte del certificato | 422 `validation` su `enabled` (`PATCH`), senza campo (ricarica) |
  | Coppia non valida | 422 `validation`, messaggio della coppia (testi del dominio, senza percorsi) |
  | Spegnimento con tenant che usano il TLS | 409 `in_use`, `users` = slug dei tenant, `rows` = `[{tenant, extensions, phones, trunks}]` |
  | Spegnimento senza `confirm_restart: true` | 409 `restart_required` (codice nuovo) su `confirm_restart` |
  | Riavvio non confermato in tempo | 503 `unavailable` con il messaggio di oggi (Asterisk resta fermo) |
  | Rigenerazione o installazione non riuscita | 500 `operation_failed` (codice nuovo) con il messaggio fisso del dominio |

  Una funzione `sip_tls_error` nel modulo v1 fa la traduzione (precedente: `firmware_error` di
  8a); `SipTlsServiceError` non cambia.

## 11. Pagina della documentazione (`/api/v1/docs`)

Requisiti vincolanti del §28.3 di 8a, tutti; qui i dettagli che lì non ci sono.

### 11.1 Rotte

| Rotta | Contenuto | Cache |
|---|---|---|
| `GET /api/v1/docs` | pagina HTML statica (una costante, nessun dato della richiesta) | `no-cache` |
| `GET /api/v1/docs/{asset}` | uno dei file di una tabella fissa, 404 `not_found` (errore unico) per ogni altro nome | vedi sotto |

File della tabella **[scelta del redattore]**:
- `scalar-<versione>.js`: il bundle vendorizzato (`dist/browser/standalone.js` del pacchetto),
  `include_bytes!`, `text/javascript; charset=utf-8`, `Cache-Control: public, max-age=31536000,
  immutable` (la versione nel nome cambia con il bundle);
- `docs-<versione del pacchetto>.js`: lo script d'avvio nostro (§11.4), `no-cache`;
- `docs-<versione del pacchetto>.css`: il tema (§11.5), `no-cache`.

I nostri due file sono piccoli e cambiano con il codice senza cambiare versione durante lo
sviluppo: `no-cache` evita una pagina con lo script vecchio; la cache lunga vale per il bundle,
l'unico grande. Tutte e due le rotte: pubbliche (`PublicRoute` con il motivo, come
`openapi.json`), `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`; la pagina
anche la CSP del §11.6. Il firewall le tratta come `openapi.json` («web del tenant»).

### 11.2 Vendoring

- Cartella `crates/yggdrasil-server/vendor/scalar/` con `standalone.js`, il `package.json` del
  pacchetto, il suo `LICENSE` e, se il pacchetto le ha, le note di licenza delle dipendenze
  incluse nel bundle (`*.LICENSE.txt` o simili); file `VERSION` (versione esatta) e `SHA256SUMS`
  (SHA-256 del tarball di npm e di ogni file vendorizzato).
- **Versione fissata**: l'ultima `1.x` stabile di `@scalar/api-reference` il giorno del Task 4,
  scritta in `VERSION` e nella costante `SCALAR_VERSION` del codice **[scelta del redattore]**.
- Script `packaging/dev/vendor-scalar.sh <versione> <sha256 del tarball>`: scarica
  `https://registry.npmjs.org/@scalar/api-reference/-/api-reference-<versione>.tgz` in una
  cartella temporanea vuota, verifica lo SHA-256 (si ferma se diverso), estrae solo i file sopra
  senza eseguire nulla del pacchetto (nessun `npm install`, nessuno script), verifica `"license":
  "MIT"` e la versione nel `package.json`, scrive `VERSION` e `SHA256SUMS`. È l'unico punto in cui
  il prodotto tocca la rete per Scalar, e solo sulla macchina di sviluppo.
- **Test Rust** (`api_v1_docs.rs`): legge `vendor/scalar/package.json` e verifica `license ==
  "MIT"`, `name == "@scalar/api-reference"` e `version == SCALAR_VERSION`; ricalcola lo SHA-256
  dei file vendorizzati e lo confronta con `SHA256SUMS`; verifica che il bundle servito sia byte
  per byte il file vendorizzato.

### 11.3 Ripiego

Se il Task 4 trova che la licenza nel `package.json` non è `MIT`, che il bundle chiede
`'unsafe-eval'` o una risorsa fuori origine che la configurazione non spegne (§11.6), o che una
prova del §11.7 fallisce senza rimedio nella configurazione: **Swagger UI 5** (`swagger-ui-dist`,
Apache-2.0) con le stesse regole (cartella `vendor/swagger-ui/`, versione e SHA-256 fissati,
script di vendoring gemello, test della licenza `Apache-2.0`, `withCredentials: false` e
`requestInterceptor` che mette `credentials: "omit"`, tema del pannello sulle variabili di Swagger
UI, nessun CDN). Il Task 4 annota nel JOURNAL quale dei due è finito nel prodotto e perché.

### 11.4 Script d'avvio e configurazione

La pagina carica, in quest'ordine e senza attributi `async`: `docs-<v>.css`, `docs-<v>.js`,
`scalar-<v>.js`. Lo script nostro, prima che il bundle faccia qualunque cosa:

1. **Tema**: legge `localStorage["yggdrasil-tema"]` come `THEME_INIT_SCRIPT` del pannello (in
   mancanza, `prefers-color-scheme`) e mette la classe `dark` su `<html>`.
2. **Richieste senza cookie**: rimpiazza `window.fetch` con una funzione che chiama l'originale
   con `credentials: "omit"` qualunque cosa chieda il chiamante (anche dentro un `Request`), e
   `XMLHttpRequest.prototype.send` con una versione che rifiuta le richieste (il bundle non deve
   usarlo: per la stessa origine un `XMLHttpRequest` manda sempre i cookie) **[scelta del
   redattore]**.
3. **Avvio** a `DOMContentLoaded` con `Scalar.createApiReference("#app", config)`:
   - `url: "/api/v1/openapi.json"`;
   - `withDefaultFonts: false` (il font è Inter dal binario, §11.5);
   - nessun `proxyUrl` (la chiave non c'è nell'oggetto);
   - `authentication: { preferredSecurityScheme: "bearer" }`;
   - `persistAuth: false`: il token resta solo nella memoria della pagina, mai in
     `localStorage` **[scelta del redattore]**;
   - `servers: [{ url: location.origin }]`: le prove vanno solo all'origine della pagina;
   - tema: `theme: "none"`, `darkMode` o `forceDarkModeState` dallo stato del punto 1,
     `hideDarkModeToggle: true` (il tema lo sceglie il pannello);
   - spente le funzioni che chiamano servizi esterni o aprono client esterni: il pulsante del
     client di Scalar (`hideClientButton: true`), l'assistente e l'MCP, la telemetria, gli
     strumenti per sviluppatori, se la versione fissata li ha. Il Task 4 elenca nel codice, con un
     commento, ogni opzione della versione fissata che tocca la rete e il valore scelto.

Nessuno script in linea: la pagina è HTML fisso con tre riferimenti `'self'`.

### 11.5 Tema

`docs-<v>.css` è, nell'ordine, `style/theme.css` del pannello (`include_str!`, così segue il
pannello senza copie) e un file nostro `api_v1/docs/scalar-theme.css` che mappa le variabili del
pannello su quelle di Scalar, in chiaro e in `.dark`: `--scalar-background-1/2/3` da
`--background`, `--card`, `--muted`; `--scalar-color-1/2/3` da `--foreground`,
`--muted-foreground`; `--scalar-color-accent` e `--scalar-background-accent` da `--primary`;
`--scalar-border-color` da `--border`; `--scalar-radius` da `--radius`; `--scalar-font` da
`--font-sans`. Il font Inter si carica da `/fonts/InterVariable.woff2` con un `@font-face` nello
stesso file (stessa origine). I nomi esatti delle variabili di Scalar sono quelli della versione
fissata (il Task 4 li verifica nel bundle).

### 11.6 Content-Security-Policy

Sulla pagina:

```
default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; font-src 'self';
img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none';
form-action 'none'
```

`'unsafe-inline'` solo negli stili: il bundle mette stili nel DOM a runtime (componenti con stili
propri e attributi `style`), e senza la pagina non si disegna; nessuno script in linea è ammesso.
`img-src data:` per le icone in linea del bundle. Se la versione fissata vuole altro (per esempio
`worker-src 'self' blob:` per un worker), il Task 4 lo aggiunge con un commento nel codice e una
riga nel JOURNAL; `'unsafe-eval'` e qualunque origine esterna mai: in quel caso ripiego (§11.3).
Anche le risposte d'errore della pagina e dei file non hanno bisogno di CSP (JSON o
JavaScript).

### 11.7 Prove della pagina

- **Test Rust** (`api_v1_docs.rs`): 200, `Content-Type`, CSP esatta, `nosniff`, cache delle tre
  forme; nessun `http://` né `https://` nella pagina, nello script d'avvio e nel CSS; nessuna
  chiave `proxyUrl` nello script d'avvio, `withDefaultFonts: false` presente; nome sconosciuto
  404 con l'errore unico; senza sessione 200; inventario (§21).
- **Bundle**: «nessun URL esterno nel bundle servito» (§28.3 di 8a) vale come **nessuna risorsa
  caricata da fuori**: un bundle di Scalar contiene comunque stringhe con URL (spazi dei nomi
  SVG e XML, link della documentazione, valori predefiniti di opzioni spente) che non si caricano.
  Le due difese sono la CSP, che il browser applica qualunque cosa contenga il bundle, e un elenco
  `vendor/scalar/EXTERNAL_HOSTS` scritto dal Task 4: ogni host che compare nel bundle con il
  motivo per cui non si carica. Un test Rust estrae gli host dal bundle e fallisce se ce n'è uno
  fuori elenco (un aggiornamento del bundle che porta un host nuovo si ferma lì) **[scelta del
  redattore]**.
- **Browser headless** (Task 4, sulla macchina di sviluppo, con lo strumento di
  `packaging/dev/ui-screenshots.mjs`): la pagina aperta sul demo locale fa solo richieste alla
  propria origine, nessuna violazione della CSP nella console, una prova di `GET /api/v1/users`
  con un token d'applicazione va a buon fine e la richiesta non ha l'header `Cookie` anche con la
  sessione del pannello aperta nello stesso browser; una prova senza token dà 401. Esito e
  versione nel JOURNAL. Screenshot in chiaro e in scuro per il controllo visivo dell'utente.
- **f4j** (§25, caso 11): le stesse verifiche HTTP nel container, più la somma SHA-256 del bundle
  servito uguale a quella di `SHA256SUMS`.

## 12. Rotta interna del pannello

`GET /platform/backup/file/{nome}` (link «Scarica» della pagina dei backup) resta **dove la apre
il pannello**, con la sessione della piattaforma e il comportamento di oggi (anche senza
`ClientAddr`: audit senza IP). Passa in `panel_files::platform_router` accanto alle due rotte dei
firmware di 8a, con il suo `PanelRoute { route, reason }`; il codice dello streaming sta in un
punto usato dalla rotta del pannello e dalla v1 **[scelta del redattore]**. Le risposte d'errore
restano quelle di oggi per la pagina (testo semplice: il browser apre il link). Il test
`every_panel_route_exists_and_refuses_bearer` la prova: col cookie della piattaforma risponde,
con un Bearer 401.

## 13. Cancellazione del router vecchio

### 13.1 `app.rs` alla fine

Monta: login e logout del tenant (`mount_with_tenant_prefix` con `resolve_tenant`) e della
piattaforma, `health_router`, `panel_files::router`, `panel_files::platform_router`, il router
pubblico dei telefoni (`provisioning::router`), `api_v1::router`, `ui::router`, sotto
`http_firewall`. Nient'altro. I commenti di `app.rs` che nominano i «router di dominio» si
riscrivono.

### 13.2 Codice spostato o tolto

| Oggi | Dopo |
|---|---|
| `security/rest.rs`, `backup/rest.rs`, `sip_tls/rest.rs` e i loro `pub mod rest` | tolti |
| `security::rest::require_client_addr` | `platform_auth::require_client_addr` (usato da `panel_files::platform_router`) **[scelta del redattore]** |
| `security::rest::outcome_name` | `Outcome::name()` in `security/detector.rs` (usato da `ui_security.rs` e dalla v1) |
| `security::rest::BanView`, `EventView` | tipi v1 del §8 |
| download di `backup/rest.rs` | aiuto comune (§12) |
| commenti che nominano la REST vecchia (`services/backup.rs`, `services/security.rs`, `services/sip_tls.rs`, `yggdrasil-ui/src/server/{security,backup}.rs`) | nominano la v1 |

### 13.3 Inventario della REST tolta

File nuovo `tests/it/api_v1_legacy_inventory.rs` **[scelta del redattore]**:
- le liste delle rotte vecchie tolte dai test d'inventario di 7a (`api_v1_config_inventory.rs`,
  71), 7b (`api_v1_call_apps_inventory.rs`, 60), 8a (`api_v1_provisioning_inventory.rs`, 36)
  diventano costanti `pub(crate)` dei loro moduli; la lista di 8b (20, allegato A) nasce qui;
- `legacy_routes_are_187` conta le quattro liste e verifica che non abbiano doppioni;
- `legacy_routes_gone`: ognuna delle 187, con valori concreti, contro `app_router` con la
  sessione adatta (del tenant per le rotte `/{tenant}/…`, della piattaforma per `/platform/…`):
  mai 2xx, mai `application/json` come API; le eccezioni sono le `PanelRoute` (che hanno il loro
  test) e il riuso di un percorso da parte di una pagina del pannello (`text/html`);
- `every_declaration_is_known`: ogni `PermissionDeclaration` è una rotta v1 di `all_routes`, una
  pagina del pannello (`UI_PAGES`), una server function o una `PanelRoute`; ogni `PlatformRoute`
  è una rotta v1; ogni `PublicRoute` sotto `/api/v1` è `openapi.json`, `docs` o `docs/{asset}`.
- I test di 7a, 7b e 8a che provano le loro rotte assenti restano (controllano anche i corpi);
  `no_old_tenant_declarations` di 8a resta, il controllo nuovo lo allarga alla piattaforma.

## 14. Firewall HTTP

`service_of` (`security/firewall.rs`) tratta il segmento `/api/v1/platform` come
`Service::WebPlatform`, come `/platform` **[scelta del redattore]**: dopo 8b le rotte di gestione
della sicurezza stanno lì, e con `web_piattaforma: solo_fidate` devono restare chiuse a chi il
pannello della piattaforma rifiuta. Il controllo anti-chiusura del servizio usa già
`Service::WebPlatform` per l'IP della richiesta, quindi resta coerente. Test unitario accanto a
`platform_and_setup_paths_are_platform`, prova nella f4j (caso 12). Le rotte v1 del tenant e
`/api/v1/docs` restano «web del tenant».

## 15. Servizi

Funzioni nuove accanto a quelle di oggi; le regole restano dove sono:
- `security::patch_access(state, ctx, AccessPatch)`, `security::patch_settings(state, ctx,
  RulesPatch)`: leggono, uniscono, validano con le funzioni di oggi e scrivono una volta, sotto
  `WRITE_LOCK`, con l'audit di oggi una volta sola;
- `security::ban(state, id) -> Result<Ban, ServiceError>` (attivo o degli ultimi 30 giorni);
- `security::network(state, cidr) -> Result<NetworkView, ServiceError>`, o la stessa cosa nel
  modulo v1 sopra `networks()` (a chi costruisce);
- `seq` negli eventi del rilevatore (`EventRow::seq`, contatore nell'anello);
- `backup::patch_settings(state, ctx, BackupSettingsPatch)` sopra `save_settings`;
- nessuna funzione nuova in `services::sip_tls`.

I tipi `*Patch` usano `double_option` dove `null` ha senso (nessuno dei campi di 8b lo ammette:
`null` su un campo di questi `PATCH` è 422).

## 16. Pannello e TUI

Invariati, salvo:
- un **link alla documentazione** «Documentazione dell'API» nell'intestazione della pagina delle
  applicazioni del tenant (dove si creano i token), con il componente rust-ui del link-pulsante
  già usato dal pannello e il testo in `yggdrasil-ui`; apre `/api/v1/docs` in una scheda nuova
  (`rel="noopener"`) **[scelta del redattore]**;
- `ui_security.rs` usa `Outcome::name()`;
- il link «Scarica» dei backup resta `/platform/backup/file/{nome}` (§12).

Verificato nel codice il 2026-12-13: le pagine della sicurezza, dei backup e del SIP TLS
(`ui_security.rs`, `ui_backup.rs`, `ui_sip_tls.rs`) e la TUI (`tui_channel`) chiamano
`services::*`; il solo percorso REST di 8b nel codice del pannello è il download.

## 17. Errori

La tabella del §16 di 7a, del §18 di 7b e del §19 di 8a vale com'è, con in più:

| Caso | Stato e codice |
|---|---|
| Rotta della piattaforma con un Bearer o con la sessione di un tenant | 401 `unauthenticated` |
| Scrittura senza `ClientAddr` | 403 `forbidden` (oggi 403 senza corpo) |
| Rete, accesso o blocco che chiuderebbe fuori l'IP della richiesta | 409 `conflict`, messaggio con l'IP (§17.1) |
| Rete già in elenco | 409 `duplicate` su `network` |
| Elenco delle reti pieno | 409 `limit_reached` |
| IP fidato in un blocco manuale | 422 `validation` su `ip` |
| Valore del dominio sconosciuto in un corpo o in un filtro | 422 `validation` sul campo |
| Nome di backup non valido | 422 `validation` su `name` (oggi 400) |
| Backup o ripristino già in corso | 409 `conflict` |
| Tenant non valido o assente dal backup | 422 `validation` su `tenant` |
| Migrazioni sconosciute nel backup | 422 `validation` su `migrations`, con i nomi nel messaggio |
| Backup illeggibile (archivio o chiave) | 422 `validation` su `name`, messaggio fisso (§17.2) |
| Spazio insufficiente per il ripristino | 507 `insufficient_storage` |
| Backup non disponibili (contesto non costruito) | 503 `unavailable` |
| Backup o ripristino non riuscito | 500 `operation_failed` con il testo di `failure_message` (§17.2) |
| SIP TLS | tabella del §10 |

### 17.1 Mappatura comune

Due cambi validi per tutta la v1 **[scelta del redattore]**:
- codici nuovi **`operation_failed`** (500: un'operazione lunga non riuscita, con un messaggio
  nostro che dice cosa è successo e cosa resta da fare) e **`restart_required`** (409);
  aggiunte compatibili, `ErrorDetail` le elenca;
- `LockOut { ip }` dà un messaggio con l'IP («Il salvataggio escluderebbe il tuo indirizzo <ip>
  dal pannello della piattaforma.»), come il testo di oggi del pannello
  (`yggdrasil_ui::security::LOCKOUT_TEMPLATE`), invece di quello generico.
`ServiceError::Failed` resta `internal` nella mappatura comune: i backup lo traducono nel loro
modulo (§17.2).

### 17.2 Errori dei backup

Una funzione `backup_error` nel modulo v1 (precedente: `firmware_error` di 8a) traduce gli errori
di `services::backup` prima della mappatura comune:
- `Failed { message }` → `yggdrasil_ui::backup::failure_message(&message)`: «backup non
  disponibili» 503 `unavailable`, «spazio insufficiente» 507 `insufficient_storage`, gli altri
  500 `operation_failed` con il testo del pannello (il nome del backup di sicurezza è l'unico
  parametro, e solo se ha la forma di un nome di backup);
- `Malformed`/`Invalid` con i campi italiani del servizio (`nome`, `ora`, `conserva`,
  `migrazioni`) → gli stessi errori sui campi della v1 (`name`, `time`, `keep`, `migrations`);
- archivio illeggibile (oggi `Invalid` su `nome` con «backup illeggibile: <errore di age o
  dell'archivio>») → 422 su `name` con «Il backup non si legge: file danneggiato o cifrato con
  un'altra chiave.»; il testo originale va nel log. Per distinguerlo il servizio dà il campo
  `archive` invece di `nome` (cambio di una riga in `from_restore_error`; il pannello e la TUI non
  leggono quel campo: il Task 1 lo verifica).

> Nota del 2026-12-13: il campo `archive` di `from_restore_error` non c'è. Per il Ruling 5 del ledger
> (`.superpowers/sdd/2026-12-13-phase4-platform-b/progress.md`) la v1 distingue `Invalid` da `Malformed`
> sul campo `nome`: l'archivio illeggibile resta `Invalid` su `nome` e il servizio non cambia.
Il messaggio di oggi del servizio non arriva mai al client della v1.

## 18. Audit

Nessuna azione nuova: le voci di oggi di `platform_audit` con l'amministratore della sessione e
l'IP del `ClientAddr`: `security.network.add`, `security.network.remove`, `security.access.set`,
`security.ban.add`, `security.ban.remove`, `security.settings.set`, `backup.settings`,
`backup.run`, `backup.download`, `backup.delete`, `backup.restore.tenant`, `sip_tls.enable`,
`sip_tls.disable`, `sip_tls.reload`. I servizi nuovi (`patch_access`, `patch_settings` della
sicurezza e dei backup) scrivono la voce della funzione su cui poggiano, una volta. Le letture
non scrivono audit, salvo il download (come oggi). Mai la chiave di recupero, un PEM o il
contenuto di un backup.

## 19. Permessi

Nessuna `PermissionDeclaration`: le rotte della piattaforma hanno `V1Platform` e una
`PlatformRoute` ciascuna (26); le due della documentazione una `PublicRoute` ciascuna. Il test
`platform_routes_are_declared_exactly` copre le 26 senza modifiche.

## 20. Mappa riassuntiva

21 rotte vecchie: 20 tolte, 1 rotta interna del pannello; 28 rotte v1.

| Famiglia | Rotte vecchie tolte | Rotte del pannello | Rotte v1 |
|---|---|---|---|
| Reti (§8.1) | 3 | 0 | 4 |
| Accesso (§8.2) | 2 | 0 | 2 |
| Blocchi (§8.3) | 3 | 0 | 4 |
| Eventi (§8.4) | 1 | 0 | 1 |
| Regole (§8.5) | 2 | 0 | 2 |
| Controllo (§8.6) | 1 | 0 | 1 |
| Backup (§9) | 5 | 1 | 9 |
| SIP TLS (§10) | 3 | 0 | 3 |
| Documentazione (§11) | 0 | 0 | 2 |

Il download dei backup conta fra le 5 tolte come rotta API e resta come rotta del pannello (§12):
le rotte vecchie sono 6 per i backup, 5 sostituite da sole e 1 che continua a esistere per la
pagina. Rotte v1 nuove senza una vecchia: `GET …/networks/{network}`, `GET …/bans/{id}`, `GET
…/backup/settings`, `GET …/backup/files/{name}` e le due della documentazione.

## 21. OpenAPI e inventario

- Moduli nuovi in `api_v1/`: `platform_security.rs`, `platform_backup.rs`,
  `platform_sip_tls.rs`, `docs.rs` (con `docs/scalar-theme.css`), ciascuno con `ROUTES` e (i primi
  tre) `Doc`, aggiunti ad `all_routes()` e a `openapi()` dal Task 1 (moduli vuoti), così i task
  paralleli non toccano `mod.rs`.
- Tag OpenAPI `platform`, come le rotte della piattaforma di oggi; `security(("platform_session"
  = []))`; 401 su ogni rotta, 403 sulle scritture, nessun 429.
- `ToSchema` dietro la feature `openapi` su `Zone`, `Access`, `BanScope`, `BanRule`, `RuleId`,
  `RuleSettings`, `TenantTlsUse`, `CertSource` (`yggdrasil-telephony`) e diretta su
  `SipTlsStatus`, `ActiveCertView`, `LastErrorView`, `CheckResult`, `BackupKind` e i tipi v1 del
  §7, tutto nel Task 1.
- Il download si documenta con risposta `application/octet-stream` (precedente: audio di 7b).
- `QUERY_FIELDS` impara i filtri nuovi (`zone`, `implicit`, `history`, `scope`, `source`,
  `outcome`, `ip`, `kind`) in fondo all'elenco.
- Inventario: `NOT_IN_OPENAPI` di `api_v1_inventory.rs` diventa un elenco con
  `/api/v1/openapi.json`, `/api/v1/docs` e `/api/v1/docs/{asset}`, ciascuno con la sua
  `PublicRoute`; `every_v1_route_is_documented_and_vice_versa` e `every_v1_route_declares_permission`
  le saltano come oggi saltano `openapi.json`.
- Le rotte di 8b documentano anche il 403 dove accade (scritture); il passaggio sulle letture di
  `/platform/` di 8a e di `platform.rs` resta nel backlog.

## 22. Rotte v1: elenco esatto

| # | Metodo | Percorso | Ingresso | Audit |
|---|---|---|---|---|
| 1 | GET | `/api/v1/platform/security/networks` | piattaforma | — |
| 2 | POST | `/api/v1/platform/security/networks` | piattaforma, `ClientAddr` | `security.network.add` |
| 3 | GET | `/api/v1/platform/security/networks/{network}` | piattaforma | — |
| 4 | DELETE | `/api/v1/platform/security/networks/{network}` | piattaforma, `ClientAddr` | `security.network.remove` |
| 5 | GET | `/api/v1/platform/security/access` | piattaforma | — |
| 6 | PATCH | `/api/v1/platform/security/access` | piattaforma, `ClientAddr` | `security.access.set` |
| 7 | GET | `/api/v1/platform/security/bans` | piattaforma | — |
| 8 | POST | `/api/v1/platform/security/bans` | piattaforma, `ClientAddr` | `security.ban.add` |
| 9 | GET | `/api/v1/platform/security/bans/{id}` | piattaforma | — |
| 10 | DELETE | `/api/v1/platform/security/bans/{id}` | piattaforma, `ClientAddr` | `security.ban.remove` |
| 11 | GET | `/api/v1/platform/security/events` | piattaforma | — |
| 12 | GET | `/api/v1/platform/security/rules` | piattaforma | — |
| 13 | PATCH | `/api/v1/platform/security/rules` | piattaforma, `ClientAddr` | `security.settings.set` |
| 14 | GET | `/api/v1/platform/security/check` | piattaforma | — |
| 15 | GET | `/api/v1/platform/backup` | piattaforma | — |
| 16 | GET | `/api/v1/platform/backup/settings` | piattaforma | — |
| 17 | PATCH | `/api/v1/platform/backup/settings` | piattaforma, `ClientAddr` | `backup.settings` |
| 18 | POST | `/api/v1/platform/backup/run` | piattaforma, `ClientAddr` | `backup.run` |
| 19 | GET | `/api/v1/platform/backup/files` | piattaforma | — |
| 20 | GET | `/api/v1/platform/backup/files/{name}` | piattaforma | — |
| 21 | GET | `/api/v1/platform/backup/files/{name}/file` | piattaforma | `backup.download` |
| 22 | DELETE | `/api/v1/platform/backup/files/{name}` | piattaforma, `ClientAddr` | `backup.delete` |
| 23 | POST | `/api/v1/platform/backup/files/{name}/restore` | piattaforma, `ClientAddr` | `backup.restore.tenant` |
| 24 | GET | `/api/v1/platform/sip-tls` | piattaforma | — |
| 25 | PATCH | `/api/v1/platform/sip-tls` | piattaforma, `ClientAddr` | `sip_tls.enable` / `sip_tls.disable` |
| 26 | POST | `/api/v1/platform/sip-tls/reload` | piattaforma, `ClientAddr` | `sip_tls.reload` |
| 27 | GET | `/api/v1/docs` | pubblica | — |
| 28 | GET | `/api/v1/docs/{asset}` | pubblica | — |

## 23. Test Rust da convertire

| File | Cosa usa oggi | Asserzioni (2026-12-13) | Conversione |
|---|---|---|---|
| `security_api.rs` | `security::rest::router` | 155 | v1 (§8) |
| `backup_api.rs` | `backup::rest::router` | 124 | v1 (§9); il download anche sulla rotta del pannello |
| `sip_tls_api.rs` | `sip_tls::rest::router` | 145 | v1 (§10) |
| `ui_backup.rs` | `backup::rest::router` per il download come la pagina | 68 | rotta del pannello (§12) |
| `api_v1_inventory.rs` | `NOT_IN_OPENAPI` singolo, `PanelRoute` | — | elenco delle eccezioni (§21), la rotta del download |
| `api_v1_config_inventory.rs`, `api_v1_call_apps_inventory.rs`, `api_v1_provisioning_inventory.rs` | liste locali | — | liste `pub(crate)` (§13.3) |
| `security_firewall.rs` o il test unitario di `firewall.rs` | — | — | `/api/v1/platform/…` è web della piattaforma (§14) |

Regole: quelle del §22 della spec di 7a; asserzioni per file almeno quelle della linea di base,
salvo i casi annotati con il motivo (il 403 senza corpo che diventa errore unico conta come una
asserzione più forte, non meno). Nuovi: `api_v1_docs.rs` (§11.7), `api_v1_legacy_inventory.rs`
(§13.3).

## 24. Sezioni end-to-end da convertire

### 24.1 Sezioni

| Sezione | Righe grezze | Risorse |
|---|---|---|
| 16m | 30 | reti, accesso, blocchi, eventi, regole, controllo; aiuti `sec_*` |
| 16n | 15 | sicurezza (4), backup (12; aiuto `bk_send`) |
| 16o | 6 | reti (aiuti `sec_*`) |
| 16q | 2 | backup |
| 16r | 22 | sicurezza (3), backup (2), SIP TLS (17) |
| 16s | 13 | sicurezza (6), backup (2), SIP TLS (5) |
| 16t | 4 | backup e ripristino |
| 16u | 4 | backup e ripristino |
| 16v | 8 | sicurezza (1), backup (4), SIP TLS (3) |
| f4b | 2 | backup |
| f4i | 2 | reti (aiuti `sec_*`) |

Il Task 1 rifà il conteggio per chiamate (lezione di 7a), trova gli aiuti con percorsi di 8b
(dal grep: `sec_send`, `sec_add_network`, `sec_remove_network`, `bk_send`, e quelli dentro le
sezioni) e decide dove si convertono: un aiuto convertito converte tutte le sezioni che lo usano.
In più:
- f4a: il filtro dei prefissi del confronto esatto aggiunge `/api/v1/platform/security`,
  `/api/v1/platform/backup`, `/api/v1/platform/sip-tls` (le rotte della documentazione non sono
  nell'OpenAPI), o la f4a diventa rossa al merge;
- i download che provano la pagina dei backup (rotta del pannello) restano come sono; quelli che
  provano la REST passano alla v1.

### 24.2 Regole della conversione

Quelle del §23.2 di 7a, del §25.1 di 7b e del §26.2 di 8a, più:

| Oggi | v1 |
|---|---|
| `PUT /platform/security/access` con i quattro campi | `PATCH` con i campi che il corpo mandava; un corpo senza `sip`/`web_*` (oggi `"tutti"`) li manda espliciti |
| `PUT /platform/security/settings` | `PATCH …/rules`, `recidive_s` → `repeat_memory_s` |
| `GET …/networks` → `{entries, implicit}` | `GET …/networks?limit=200`, `items` con `implicit` |
| `GET …/bans` → lista con `start`/`end` in secondi | `items` con `started_at`/`ends_at` RFC 3339 (i confronti di tempo con `date -d`) |
| `GET …/events` → lista con `at` in secondi | `items` con `at` RFC 3339 e `seq` |
| `GET …/check` → lista | `d["checks"]` |
| `GET /platform/backup` → `{impostazioni, …, file}` | `GET …/backup` per lo stato, `…/backup/settings`, `…/backup/files?limit=200` |
| `PUT …/impostazioni` | `PATCH …/backup/settings` con i campi in inglese (tutti espliciti se il `PUT` contava sui predefiniti) |
| `POST …/esegui` → `{nome}` | `POST …/backup/run` → `{name}` |
| `…/file/{nome}` e `…/ripristina` | `…/files/{name}/file` e `…/files/{name}/restore`, risposta in inglese |
| 400 del nome non valido | 422 `validation` su `name` |
| `PUT /platform/sip-tls {enabled, restart}` | `PATCH {enabled, confirm_restart}` |
| 409 `{"message", "references"}` | 409 `in_use` con `d["error"]["users"]` e `d["error"]["rows"]` |
| 409 del riavvio da confermare (testo) | 409 `restart_required` |
| 403 senza corpo (nessun `ClientAddr`) | 403 `forbidden` |

### 24.3 Dipendenze e 16s

Ogni sezione convertita deve girare con `E2E_SECTIONS` ridotto: il Task 1 cerca le risorse di 8b
preparate da sezioni non dichiarate in `deps` di `e2e_select` (gli aiuti `sec_*` della 16m e
`bk_send` della 16n sono definizioni, che `skip_section` esegue anche nelle sezioni saltate) e il
piano le dichiara. La 16s si converte e si prova solo se la macchina gira sul kernel dei moduli
installati (`uname -r` uguale a una cartella di `/lib/modules`); altrimenti resta non provata nel
JOURNAL, come in 7a, 7b e 8a, con le stesse rotte provate dalla f4j.

## 25. Prova end-to-end: sezione f4j

Su debian-12 e alpine-3.22, dopo la `f4i` e prima della 17, con `[f4j]=16c` in `e2e_select`
(tenant acme e beta, amministratore della piattaforma, container dei telefoni SIPp come rete non
fidata). La f4j rimette ogni impostazione della piattaforma che tocca allo stato trovato
all'inizio. Valori liberi da verificare con grep nel Task 1: rete `198.51.100.0/24` (bloccata) e
`192.0.2.0/24` (fidata), IP da bloccare `203.0.113.77`, prefisso `f4j`. Applicazione `f4j-app`
(`Users: Lettura`) per il Bearer.

1. **Contratto**: l'OpenAPI ha esattamente le 26 rotte di 8b (confronto esatto sui tre
   prefissi); le 20 rotte vecchie tolte non danno 2xx né JSON con `$platform_cookie`; la rotta
   del pannello del download risponde col cookie della piattaforma.
2. **Solo la sessione della piattaforma**: `GET /api/v1/platform/security/access` col token di
   `f4j-app` 401, con la sessione di acme 401, con `$platform_cookie` 200; una scrittura senza
   origine giusta rifiutata dal controllo d'origine.
3. **Reti**: `POST` di `192.0.2.0/24` `fidata` → 201; l'elenco ha la rete e `127.0.0.0/8` con
   `implicit: true`; `GET …/networks/192.0.2.0%2F24` 200; un secondo `POST` 409 `duplicate`;
   `zone: "aperta"` 422 su `zone`; `DELETE` 204, poi 404; `DELETE …/127.0.0.0%2F8` 404.
4. **Accesso**: `PATCH {"provisioning": "solo_fidate"}` → 200 e `sip`, `web_tenant`,
   `web_platform` invariati (con il `PUT` di oggi sarebbero tornati a `"tutti"`); `PATCH {}` 422;
   accesso riportato.
5. **Blocchi**: `POST {"ip": "203.0.113.77", "duration_s": 600, "scope": "web"}` → 201 con
   `started_at` e `ends_at` RFC 3339 a dieci minuti di distanza e `active: true`; `GET …/bans/{id}`
   200; `?history=forse` 422 su `history`; un blocco di `127.0.0.1` 422 su `ip`; `duration_s: 30`
   422 su `duration_s`; `DELETE` 204; con `?history=true` il blocco c'è con `active: false`.
6. **Eventi**: tre login sbagliati della piattaforma da `127.0.0.1` (fidato: `ignorato_fidato`,
   nessun blocco) → `GET …/events?limit=2` ha due eventi con `at` RFC 3339 e `seq` decrescenti,
   la pagina dopo ha il terzo; filtro `outcome=ignorato_fidato`.
7. **Regole**: `PATCH {"ban_base_s": <valore>}` → 200 e le regole invariate; `PATCH
   {"sip_scan": {"enabled": true, "threshold": 0, "window_min": 5}}` 422 su
   `sip_scan.threshold`; regole riportate.
8. **Controllo**: `GET …/check` 200 con `checks` non vuoto e `id`, `level`, `title`, `remedy`.
9. **Backup**: `GET …/backup/settings`; `PATCH {"keep": 5}` → 200 e gli altri invariati;
   `PATCH {"time": "25:00"}` 422 su `time`; `POST …/backup/run` → 202 con `name` e `Location`;
   un secondo `POST` subito dopo 409 o 202 (secondo i tempi; si controlla solo che non sia 5xx);
   attesa del file in `GET …/backup/files` (al più 120 s); `GET …/files/{name}` con `kind:
   "manuale"`; `GET …/files/{name}/file` con `Content-Length` uguale a `size`,
   `Content-Disposition` e `no-store`; `GET …/files/nome%20sbagliato` 422 su `name`;
   `GET …/backup` con `last_run.succeeded: true` e nessun campo `chiave`/`key` oltre a
   `recovery_key_saved`; impostazioni riportate.
10. **Ripristino**: `POST …/files/{name}/restore {"tenant": "nessuno"}` 422 su `tenant`;
    `{"tenant": "beta"}` → 200 con `safety_backup`; beta risponde dopo il ripristino (un `GET
    /api/v1/extensions` con la sessione di beta); `DELETE` del backup e del backup di sicurezza
    204; 404 dopo.
11. **SIP TLS e documentazione**: `GET /api/v1/platform/sip-tls` 200 con le chiavi di
    `SipTlsStatus`; `PATCH {}` 422 su `enabled`; `PATCH {"enabled": <stato attuale>}` 200 (nessun
    cambio, nessun riavvio quando è già spento); `POST …/reload` 200 o 422 secondo la fonte del
    container (come la lascia la 16r); `GET /api/v1/docs` senza cookie 200 `text/html` con la CSP
    esatta e nessun `http://`/`https://` nel corpo; i tre file della pagina 200 con il loro
    `Content-Type` e la loro cache, nessun URL esterno nello script d'avvio e nel CSS; lo SHA-256
    del bundle servito uguale a quello di `SHA256SUMS` (copiato nel container con lo script di
    prova); `GET /api/v1/docs/altro.js` 404 JSON.
12. **Firewall**: con `web_platform: "solo_fidate"` dalla v1, dal container dei telefoni (non
    fidato) `GET /api/v1/platform/security/access` 403 e `GET /api/v1/docs` 200; dal server
    (`127.0.0.1`) 200; accesso riportato.
13. **Audit e riservatezza**: voci `security.network.add`, `security.network.remove`,
    `security.access.set`, `security.ban.add`, `security.ban.remove`, `security.settings.set`,
    `backup.settings`, `backup.run`, `backup.download`, `backup.delete`,
    `backup.restore.tenant` con l'amministratore della piattaforma e l'IP; la chiave di recupero
    (letta dal file della chiave nel container), un PEM e un testo di MongoDB o di `age` assenti
    da ogni risposta della sezione, dal log del servizio e dall'audit.
14. **Pulizia** in ordine inverso, ognuna con il suo `check`, così una sezione rilanciata
    riparte pulita; in caso di `FALLITO` una funzione `f4j_restore` riporta almeno accesso,
    regole, reti e impostazioni dei backup (lezione della f4i).

## 26. Documenti

README (sezione API: sicurezza, backup e SIP TLS nella v1, pagina `/api/v1/docs`, codici nuovi
`operation_failed` e `restart_required`, la REST di oggi non c'è più; sezione dei backup con il
download del pannello e della v1), `packaging/README` (`f4j`, conversioni, script di vendoring),
`NOTICE` o l'elenco delle licenze di terze parti se il repository ne ha uno (Scalar, MIT),
JOURNAL, STATE (prossima azione: pezzo 9), roadmap (Fase 4: pezzo 8 chiuso), scomposizione (nota
datata: 8b chiuso, router vecchio cancellato).

## 27. Lasciato a chi costruisce

Disposizione interna dei moduli `api_v1/*`, nomi delle strutture dei corpi e degli aiuti,
ordine dei campi nelle risposte, testi esatti dei messaggi nuovi, nomi dei test non elencati,
forma degli aiuti della shell, versione esatta di Scalar (§11.2), opzioni di Scalar della
versione fissata (§11.4), posizione esatta del link nel pannello.

## 28. Rischi

- **Bundle di Scalar**: dimensione (alcuni MiB nel binario e alla prima apertura), opzioni che
  cambiano nome fra versioni, stili e worker che chiedono più CSP del previsto. Difese: versione
  fissata, prova nel browser headless, ripiego Swagger UI 5 deciso nel Task 4.
- **Richieste senza cookie**: dipendono dallo script d'avvio sopra `fetch` e dal bundle che non
  usa `XMLHttpRequest`; la prova headless controlla l'header `Cookie`.
- **Inventario dei 187**: liste di tre test esistenti da esporre senza cambiare il loro
  contenuto; un percorso vecchio riusato da una pagina del pannello va distinto da una rotta API.
- **16s non provata** sul kernel di oggi; le rotte TLS e di sicurezza che usa girano nella 16r,
  16v e f4j.
- **Firewall**: spostare `/api/v1/platform` sotto «web della piattaforma» può chiudere fuori uno
  script che oggi chiama la v1 della piattaforma da una rete non fidata con `solo_fidate`: è il
  comportamento voluto, scritto nel README.

## 29. Approcci considerati

### 29.1 Dividere 8b

| | Cosa | Contro |
|---|---|---|
| A | 8b (sicurezza e documentazione) e 8c (backup, SIP TLS, cancellazione) | due piani per 28 rotte; la cancellazione aspetta un pezzo in più |
| **B** | un pezzo solo, 8 task | un piano più lungo di quello di 8a |

Scelta: **B** (sotto le soglie di ~45 rotte e ~9 task).

### 29.2 Reti implicite

| | Cosa | Contro |
|---|---|---|
| A | oggetto `{entries, implicit}` come oggi | non è una collezione a pagine |
| **B** | una collezione con `implicit` e `reason` | un client che vuole solo le salvate filtra |
| C | due rotte (`…/networks`, `…/networks/implicit`) | una rotta in più per due-tre voci |

Scelta: **B**.

### 29.3 Cursore degli eventi

| | Cosa | Contro |
|---|---|---|
| A | posizione nell'anello | voci saltate o ripetute mentre arrivano eventi |
| **B** | `seq` crescente in memoria | un campo nuovo nel rilevatore |
| C | `at` come chiave | eventi con la stessa ora persi fra due pagine |

Scelta: **B**.

### 29.4 Accensione e spegnimento del SIP TLS

| | Cosa | Contro |
|---|---|---|
| **A** | `PATCH {enabled, confirm_restart?}` | `confirm_restart` non è un campo della risorsa |
| B | comandi `POST …/enable` e `POST …/disable {confirm_restart}` | due rotte, e la risorsa ha un campo `enabled` che non si scrive |
| C | `PUT …/enabled` | un `PUT` di un booleano, lontano dalle convenzioni |

Scelta: **A**, con la conferma documentata come tale.

### 29.5 Documentazione: Scalar o Swagger UI

Deciso dall'utente (§28.3 di 8a): Scalar, ripiego Swagger UI 5.

### 29.6 «Nessun URL esterno nel bundle»

| | Cosa | Contro |
|---|---|---|
| A | grep di `https?://` nel bundle a zero | impossibile senza ritoccare il bundle (spazi dei nomi, link della documentazione) |
| B | bundle ritoccato allo vendoring | fragile, e il file servito non è più quello verificato con lo SHA-256 |
| **C** | CSP stretta, elenco degli host presenti con il motivo, prova headless delle richieste | un elenco da tenere quando cambia la versione |

Scelta: **C**.

## 30. Ordine dei lavori

Branch `feat/phase4-platform-b` da `develop`. Il piano segue le regole delle memorie del progetto:
test solo con `packaging/dev/test.sh` e filtro, `--all` solo a fine pezzo, mai `cargo test` in
background o in parallelo fra agenti, worktree con `target` proprio, `cargo clean` fra i task
oltre la soglia.

## 31. Task del piano (indicativi)

1. **Ricognizione e contratti comuni**: conteggi per chiamata delle sezioni, aiuti e dipendenze;
   verifica dei tipi del §7 campo per campo; codici `operation_failed` e `restart_required`,
   messaggio di `LockOut`; campo `archive` in `from_restore_error`; `ToSchema`; moduli v1 vuoti
   in `all_routes()` e `openapi()`; `QUERY_FIELDS`; `platform_auth::require_client_addr`,
   `Outcome::name()`, `EventRow::seq`; firewall (§14) con il test; liste `pub(crate)` dei tre
   inventari; valori liberi della f4j.
2. **Sicurezza** (14 rotte, servizi `patch_access`, `patch_settings`, `ban`), `security_api.rs`
   convertito. Worktree.
3. **Backup e SIP TLS** (12 rotte, `backup::patch_settings`, `backup_error`, `sip_tls_error`,
   download comune e rotta del pannello in `panel_files`), `backup_api.rs`, `sip_tls_api.rs`,
   `ui_backup.rs` convertiti. Worktree.
4. **Pagina della documentazione**: vendoring con lo script, test della licenza e degli SHA-256,
   rotte, CSP, tema, script d'avvio, elenco degli host, prova headless, eventuale ripiego, link
   nel pannello. Worktree.
5. **Cancellazione del router vecchio**: tre file tolti, `app.rs`, commenti,
   `api_v1_legacy_inventory.rs`, `api_v1_inventory.rs`.
6. **Sezioni end-to-end** 16m, 16n, 16o, 16q, 16r, 16s, 16t, 16u, 16v, f4b, f4i e filtro della
   f4a.
7. **Sezione f4j**.
8. **Giri completi** su debian-12 e alpine-3.22, suite della workspace, documenti (§26).

I Task 2, 3 e 4 sono indipendenti dopo il Task 1 (moduli distinti, nessun tocco a `mod.rs`); il
Task 5 viene dopo tutti e tre; nessun testcontainer in parallelo fra agenti.

## 32. Conteggio finale

- Rotte vecchie: 21 (12 + 6 + 3); **20 tolte**, 1 resta rotta interna del pannello (`GET
  /platform/backup/file/{nome}`).
- Rotte v1 nuove: **28** (14 di sicurezza, 9 di backup, 3 di SIP TLS, 2 della documentazione),
  26 `PlatformRoute` e 2 `PublicRoute`.
- Rotte REST vecchie tolte nella Fase 4 dopo 8b: 187 (71 + 60 + 36 + 20); rotte interne del
  pannello: 14 di `panel_files.rs` (5 di import ed export, 6 dei file di 7b, 2 dei firmware, 1
  dei backup).

## 33. Allegato A — Ricognizione delle rotte vecchie (2026-12-13, HEAD `eb14d54`)

Rotte montate da `app.rs` fuori da `api_v1`, `panel_files`, il router pubblico `/_prov`, login,
logout, `/healthz` e le pagine del pannello: solo queste 21, tutte con
`authenticate_platform_admin` e `require_client_addr` (scritture senza `ClientAddr`: 403), nessuna
`PermissionDeclaration`. Verificato sui `.route(` di tutto `crates/yggdrasil-server/src`: gli altri
router sono `ui::router` (asset e pagine), `setup.rs` (solo in modalità setup) e quelli già
elencati.

| # | Metodo | Percorso di oggi | File | Destino |
|---|---|---|---|---|
| 1 | GET | `/platform/security/networks` | `security/rest.rs` | tolta → v1 #1 |
| 2 | POST | `/platform/security/networks` | `security/rest.rs` | tolta → v1 #2 |
| 3 | DELETE | `/platform/security/networks/{network}` | `security/rest.rs` | tolta → v1 #4 |
| 4 | GET | `/platform/security/access` | `security/rest.rs` | tolta → v1 #5 |
| 5 | PUT | `/platform/security/access` | `security/rest.rs` | tolta → v1 #6 (`PATCH`) |
| 6 | GET | `/platform/security/bans` | `security/rest.rs` | tolta → v1 #7 |
| 7 | POST | `/platform/security/bans` | `security/rest.rs` | tolta → v1 #8 |
| 8 | DELETE | `/platform/security/bans/{id}` | `security/rest.rs` | tolta → v1 #10 |
| 9 | GET | `/platform/security/events` | `security/rest.rs` | tolta → v1 #11 |
| 10 | GET | `/platform/security/settings` | `security/rest.rs` | tolta → v1 #12 (`…/rules`) |
| 11 | PUT | `/platform/security/settings` | `security/rest.rs` | tolta → v1 #13 (`PATCH …/rules`) |
| 12 | GET | `/platform/security/check` | `security/rest.rs` | tolta → v1 #14 |
| 13 | GET | `/platform/backup` | `backup/rest.rs` | tolta → v1 #15 e #19 |
| 14 | PUT | `/platform/backup/impostazioni` | `backup/rest.rs` | tolta → v1 #17 (`PATCH …/settings`) |
| 15 | POST | `/platform/backup/esegui` | `backup/rest.rs` | tolta → v1 #18 (`…/run`) |
| 16 | GET | `/platform/backup/file/{nome}` | `backup/rest.rs` (anche senza `ClientAddr`) | **resta rotta del pannello** (§12) → anche v1 #21 |
| 17 | DELETE | `/platform/backup/file/{nome}` | `backup/rest.rs` | tolta → v1 #22 |
| 18 | POST | `/platform/backup/file/{nome}/ripristina` | `backup/rest.rs` | tolta → v1 #23 (`…/restore`) |
| 19 | GET | `/platform/sip-tls` | `sip_tls/rest.rs` | tolta → v1 #24 |
| 20 | PUT | `/platform/sip-tls` | `sip_tls/rest.rs` | tolta → v1 #25 (`PATCH`) |
| 21 | POST | `/platform/sip-tls/reload` | `sip_tls/rest.rs` | tolta → v1 #26 |

Le rotte interne del pannello di 8a (`POST /platform/firmware`, `POST /platform/firmware/check`,
in `panel_files::platform_router`) restano come sono: le apre la pagina dei firmware con un
`XmlHttpRequest` (Ruling 4 di 8a), la v1 ha le sue (`POST /api/v1/platform/firmware` e `…/check`).
8b cambia solo lo strato che le protegge: `require_client_addr` viene da `platform_auth` invece
che da `security::rest` (stesso comportamento), e il test d'inventario del §13.3 le conta fra le
`PanelRoute`.

## 34. Scelte prese in autonomia

1. Ruling: il pezzo 8b non si divide — 28 rotte v1, 21 vecchie e 8 task stanno sotto le soglie di
   ~45 rotte e ~9 task — costo: un piano più lungo; se il Task 4 (documentazione) si allunga, si
   chiude da solo dopo gli altri senza toccare il resto.
2. Ruling: tutte le rotte di 8b sotto `/api/v1/platform/…` con `V1Platform`, nessun Bearer —
   decisione 5 della scomposizione e §28.2 di 8a — costo: nessuno.
3. Ruling: tipi v1 propri per reti, accesso, blocchi, eventi, regole, controllo e backup; entrano
   come sono `RuleSettings`, `CheckResult` e `SipTlsStatus` — nomi italiani, secondi Unix e il
   formato di MongoDB di `ServiceAccess` non vanno nella v1, gli altri tipi sono già giusti —
   costo: tipi in più da tenere allineati.
4. Ruling: elenco delle reti come una collezione con `implicit` e `reason` — una collezione a
   pagine come le altre, e un client vede in un posto solo se un IP è fidato — costo: le salvate
   si filtrano con `implicit=false`.
5. Ruling: `GET …/networks/{network}`, `GET …/bans/{id}`, `GET …/backup/settings` e `GET
   …/backup/files/{name}` nuove — completano risorse che hanno `DELETE` o `PATCH` (Ruling 11 di
   8a) — costo: quattro rotte e la funzione `security::ban`.
6. Ruling: nessun `PATCH` delle reti — oggi non c'è, e cambiare la zona di una rete è
   un'operazione da pensare con l'anti-chiusura — costo: togli e rimetti (backlog della Fase 11).
7. Ruling: campi dei blocchi `started_at`, `ends_at`, `repeat_count`, `created_by` e `active`
   calcolato; `repeat_memory_s` nelle regole — inglese della v1 e date RFC 3339 (§28.2 di 8a);
   `active` evita a ogni client il confronto con l'ora — costo: nomi diversi dal pannello.
8. Ruling: cursore degli eventi sul `seq` crescente del rilevatore — l'anello cambia di continuo
   e un cursore sulla posizione salta o ripete — costo: un campo nuovo in `EventRow`, che riparte
   con il processo.
9. Ruling: `…/rules` invece di `…/settings` per le regole — è il nome del servizio, dell'audit e
   del pannello, e reti e accesso sono anch'esse impostazioni — costo: percorso diverso da oggi.
10. Ruling: il controllo come oggetto `{checks}` senza paginazione — è un rapporto di poche voci
    fisse, non una collezione con id — costo: una forma diversa dalle collezioni.
11. Ruling: valori del dominio letti come stringa nei corpi e nei filtri — 422 sul campo con un
    testo nostro invece dell'errore di serde (convenzione dei filtri di 8a) — costo: un passo di
    conversione per campo.
12. Ruling: stato, impostazioni e file dei backup in tre risorse (`…/backup`,
    `…/backup/settings`, `…/backup/files`) — un elenco a pagine non porta lo stato, e il `PATCH`
    vuole la sua risorsa — costo: due chiamate dove oggi ce n'è una.
13. Ruling: chiave di recupero mai nella v1 — oggi esce solo dal pannello, per scelta della Fase
    2, e un token rubato della piattaforma non deve bastare a decifrare i backup — costo: il «ho
    salvato la chiave» resta un gesto del pannello.
14. Ruling: download dei backup su `…/files/{name}/file`, come gli audio di 7b — un percorso
    solo per i dati binari di una risorsa che ha anche una vista JSON — costo: nessuno.
15. Ruling: la rotta vecchia del download resta in `panel_files::platform_router` con il
    comportamento di oggi — il link «Scarica» la apre dal browser e il pannello non passa per la
    v1 (decisione 3 della scomposizione) — costo: una rotta con la sola sessione accanto alla v1.
16. Ruling: SIP TLS con `PATCH {enabled, confirm_restart?}`; `enabled` obbligatorio —
    `enabled` è l'unico campo che si scrive, la conferma del riavvio non è un dato da salvare —
    costo: un campo del corpo che non è della risorsa.
17. Ruling: codici nuovi `operation_failed` (500) e `restart_required` (409); `LockOut` con
    l'IP nel messaggio, in tutta la v1 — un ripristino che lascia un tenant sospeso o un riavvio
    da confermare non sono «Errore interno.» né un conflitto qualunque — costo: due codici
    (aggiunte compatibili).
18. Ruling: gli errori dei backup passano per `failure_message`, lo stesso testo del pannello e
    della TUI; archivio illeggibile con un testo fisso e il campo `archive` nel servizio — la v1
    non riporta testi di MongoDB o di `age` — costo: un client legge un testo meno dettagliato
    della REST di oggi (il dettaglio sta nel log).
19. Ruling: `require_client_addr` in `platform_auth` — è uno strato di autenticazione della
    piattaforma, non della sicurezza, e dopo 8b lo usa solo `panel_files` — costo: nessuno.
20. Ruling: `/api/v1/platform/…` è «web della piattaforma» per il firewall — dopo 8b la gestione
    della sicurezza sta lì, e `web_piattaforma: solo_fidate` deve chiuderla come chiude il
    pannello — costo: uno script che oggi usa la v1 della piattaforma da una rete non fidata si
    ferma (voluto, nel README).
21. Ruling: inventario unico delle 187 rotte tolte in `api_v1_legacy_inventory.rs` con le liste
    dei tre test esistenti rese `pub(crate)` — il §28.2 di 8a vuole un test su tutte, e copiare
    le liste le farebbe divergere — costo: tre test esistenti toccati nelle dichiarazioni.
22. Ruling: rotte della pagina `GET /api/v1/docs` e `GET /api/v1/docs/{asset}` con una tabella
    fissa di tre file; bundle con la versione nel nome e cache immutabile, script d'avvio e tema
    `no-cache` — due rotte bastano, e i nostri file cambiano durante lo sviluppo senza cambiare
    versione — costo: script e tema riscaricati a ogni visita (pochi KiB).
23. Ruling: `persistAuth: false`, `servers` con la sola origine della pagina, `fetch` con
    `credentials: "omit"` e `XMLHttpRequest` rifiutato dallo script d'avvio — il token non resta
    nel browser e la sessione del pannello non entra in una prova — costo: il token si riscrive a
    ogni apertura.
24. Ruling: «nessun URL esterno nel bundle» verificato come «nessuna risorsa caricata da fuori»:
    CSP stretta, elenco degli host presenti con il motivo controllato da un test, prova headless
    delle richieste — un grep a zero è impossibile senza ritoccare il bundle, e un bundle
    ritoccato non è più quello verificato — costo: l'elenco va rivisto a ogni aggiornamento.
25. Ruling: bundle servito senza compressione — nessuno strato di compressione oggi, e la cache
    immutabile lo scarica una volta per versione — costo: alcuni MiB alla prima apertura
    (backlog della Fase 11).
26. Ruling: link «Documentazione dell'API» nella pagina delle applicazioni del tenant, con
    componenti rust-ui — è dove chi integra crea il token, e il §28.3 di 8a lo permette — costo:
    un testo e un link nel pannello di un pezzo che lo dichiara invariato.
27. Ruling: f4j con `[f4j]=16c`, che riporta ogni impostazione della piattaforma che tocca e ha
    una funzione di ripristino per i fallimenti a metà — lezione della f4i (Ruling T7-a di 8a) —
    costo: una funzione di pulizia in più.
28. Ruling: 16s convertita e provata solo sul kernel dei moduli installati, rotte coperte da 16r,
    16v e f4j — stesso difetto dell'ambiente di 7a, 7b e 8a — costo: la conversione della 16s può
    restare non provata fino al riavvio.
29. Ruling: f4a aggiornata nel pezzo (filtro dei tre prefissi di 8b) — il confronto esatto
    diventerebbe rosso al merge — costo: una sezione già verde toccata.
