# Migrazione della piattaforma e del provisioning, parte a (Fase 4, pezzo 8a) — spec

Data: 2026-12-12. Scomposizione: `docs/superpowers/specs/2026-12-08-phase4-decomposition.md`,
«Pezzo 8 — Migrazione della piattaforma e del provisioning» (con la nota del 2026-12-12), le
«Convenzioni della v1» e le «Regole comuni a tutti i pezzi». Modelli: le spec dei pezzi 7a
(`docs/superpowers/specs/2026-12-10-phase4-tenant-config-a-design.md`) e 7b
(`docs/superpowers/specs/2026-12-12-phase4-tenant-config-b-design.md`), di cui questa riprende
regole, forma e mappatura degli errori senza ripeterle dove non cambiano. Parte da `develop`
dopo il merge del pezzo 7b (`6fb5e5c`, HEAD `1260cf1`) e i commit di questa spec e del suo piano;
branch `feat/phase4-platform-a`. Sezione di prova nuova **f4i**. Nessuna migrazione di dati,
nessun seed delle ACL, nessun modulo RBAC nuovo, nessuna ADR.

Il pezzo 8 ha 59 rotte vecchie, più la pagina della documentazione: oltre la soglia di un piano
solo (§6). Si divide in due spec e due piani:
- **8a** (questa): telefoni, modelli dei tasti, catalogo dei modelli, impostazioni del
  provisioning e token, directory per i telefoni, telefoni sconosciuti, file personalizzati,
  firmware del tenant, provisioning di piattaforma, TFTP e libreria dei firmware: tutto ciò che
  oggi monta `provisioning::rest::router` (con `tftp::rest`), 38 rotte vecchie;
- **8b** (dopo il merge di 8a): sicurezza (reti, accesso ai servizi, blocchi, eventi, regole,
  controllo), backup e ripristino, SIP TLS, pagina `GET /api/v1/docs` con Scalar, cancellazione
  del router vecchio. 21 rotte vecchie. Perimetro e requisiti vincolanti nel §28.

L'utente ha chiesto di andare avanti senza domande: le scelte che le fonti non fissano sono del
redattore, segnate **[scelta del redattore]** e raccolte in fondo (§32) nel formato
`N. Ruling: <cosa> — <perché> — <costo se sbagliato>`.

## 1. Perché

Dopo 7b un integratore configura con un token tutto il centralino del tenant, ma non i telefoni:
l'inventario dei telefoni, i tasti, le impostazioni del provisioning, la directory, i file
personalizzati e i firmware stanno ancora su una REST nata per il pannello e le prove, con il
tenant nel percorso, `PUT` che azzerano i campi assenti (le impostazioni della directory tornano
ai predefiniti), tre forme di 422 diverse (`{"field", "message"}`, `{"errors": [...]}` per tasti
e file, il testo semplice), elenchi senza paginazione, nessuna descrizione OpenAPI e nessun
Bearer. Le stesse famiglie lato piattaforma (URL pubblico, TFTP, libreria dei firmware) vogliono
la sessione della piattaforma su percorsi fuori da `/api/v1`.

Alla fine di 8a uno sviluppatore con un token che ha `Phones: Scrittura` aggiunge un telefono con
il MAC letto dal suo gestionale degli acquisti, gli assegna l'interno, sceglie i tasti, legge
l'URL di provisioning con il token da dare al DHCP, e il telefono scarica il suo file; un
amministratore della piattaforma carica un firmware con `curl` e lo rende predefinito per un
modello. Tutto in JSON, con l'OpenAPI e l'audit.

## 2. Obiettivi

1. **Rotte v1** per le famiglie di 8a (§8-§16) con le convenzioni della scomposizione e le regole
   del §6 della spec di 7a, con le precisazioni del §7.
2. **OpenAPI**: ogni rotta nuova con `#[utoipa::path]`, schemi delle risorse e dei corpi con tipi
   v1 propri dove i tipi del servizio non bastano (§7), 401, 403, 404, 409, 413, 422, 429, 503 e
   507 documentati dove possono accadere; inventario verde (§22).
3. **Permessi** uguali a quelli di oggi (`Phones` per il tenant, sessione della piattaforma per
   `/api/v1/platform/…`), con test 200/401/403 per ogni rotta del tenant e 401 col Bearer o con la
   sessione del tenant per ogni rotta della piattaforma.
4. **Audit** di ogni scrittura con l'attore della credenziale: le voci di oggi dei servizi
   (`phone.*`, `provisioning.*`, `phone_template.*`, `phone_file.*`, `firmware.*`,
   `tftp.settings.set`), mai un token, una password o la sorgente di un file (§20).
5. **Rotte vecchie tolte**: 36 delle 38 rotte di `provisioning/rest.rs` e `tftp/rest.rs`
   spariscono con i due file; le 2 che il pannello apre dal browser (caricamento e controllo
   preventivo dei firmware) passano a `panel_files.rs` come rotte interne del pannello (§17).
6. **Verifiche convertite**: i test Rust (§25) e le sezioni end-to-end (§26).
7. **Prova end-to-end f4i** (§27) su debian-12 e alpine-3.22.
8. **Errore unico completo**: tasti e file personalizzati non validi danno il dettaglio per riga
   nell'errore della v1, lo spazio esaurito della libreria ha il suo codice, il rendering
   occupato è un 503 `unavailable` (§19).

## 3. Non obiettivi (questo pezzo)

- Sicurezza, backup e ripristino, SIP TLS, pagina `/api/v1/docs`, cancellazione di `app.rs` dai
  router vecchi rimasti: pezzo 8b (§28).
- Approvazione dei trunk per IP e gestione dei tenant dalla piattaforma: oggi non hanno rotte
  REST, solo pannello e TUI; restano fuori dalla v1 (Ruling 3), backlog della Fase 11.
- Le rotte pubbliche dei telefoni `/_prov/{token}/…` (file, directory, firmware) e il server
  TFTP: invariati, sono il servizio che la configurazione governa, non una rotta di gestione.
- Pannello web e TUI: invariati (§23), salvo due testi d'aiuto della TUI che nominano rotte
  tolte.
- Le voci del backlog della Fase 11 lasciate da 7a e 7b (rigenerazione transazionale, `ETag`,
  `field` dei campi sconosciuti, tipi annidati tolleranti, paginazione nei servizi, `null` sui
  campi obbligatori): valgono anche per 8a e restano nel backlog, salvo dove detto.

## 4. Anti-obiettivi

- Una rotta vecchia che risponde ancora come API dopo il merge (salvo le due del §17, solo con
  la sessione della piattaforma), o una rotta v1 senza permesso dichiarato, descrizione OpenAPI o
  test 401/403.
- Un `PATCH` che cambia un campo assente (le impostazioni della directory e il provisioning di
  piattaforma oggi tornano ai predefiniti), o che scrive a metà quando una parte non è valida.
- Il token di provisioning in chiaro per chi non ha `Phones: Scrittura`, o in un log, in
  un'audit, in un `Debug`; la sorgente di un file personalizzato a chi ha solo `Lettura`; una
  password SIP in un'anteprima.
- Un messaggio di conflitto sul MAC che nomina un altro tenant o fa capire che il MAC è di un
  altro tenant oltre a quanto fa oggi (il Task 1 legge il testo di oggi e lo fissa in un test).
- Una rotta `/api/v1/platform/…` che accetta un Bearer o la sessione di un tenant.
- Un messaggio d'errore della v1 che riporta il testo di una libreria (render del file
  personalizzato, lettura del corpo del firmware, MongoDB): il dettaglio va nel log.
- Un test o una sezione end-to-end convertiti che controllano meno di prima.
- Il pannello che smette di caricare un firmware.

## 5. Stato attuale

- **v1 dopo 7b**: `api_v1/` con `V1_ROUTES` e i quindici moduli di 7a e 7b uniti da
  `all_routes()` e `openapi()`; rotte della piattaforma con l'estrattore `V1Platform` (solo
  cookie `ygg_platform_session`, Bearer rifiutato, controllo d'origine) e la dichiarazione
  `PlatformRoute` (macro `platform!`), escluse dal controllo del 429; `PanelRoute` per le rotte
  interne del pannello con il test `every_panel_route_exists_and_refuses_bearer`;
  `page::paginate`, `ApiError::invalid_field`, `V1Caller::{audit_name, permits}`,
  `double_option`, feature `openapi` di `yggdrasil-telephony`.
- **REST di oggi** che resta: 59 rotte in cinque file (ricognizione completa nell'allegato A):

  | File | Rotte | Ingresso | Parte |
  |---|---|---|---|
  | `provisioning/rest.rs` (tenant) | 27 | sessione del tenant, `Phones` | 8a |
  | `provisioning/rest.rs` (piattaforma) | 9 | sessione della piattaforma, `require_client_addr` | 8a |
  | `tftp/rest.rs` (montato da `provisioning/rest.rs`) | 2 | come sopra | 8a |
  | `security/rest.rs` | 12 | come sopra | 8b |
  | `backup/rest.rs` | 6 | come sopra | 8b |
  | `sip_tls/rest.rs` | 3 | come sopra | 8b |

  Le 32 rotte della piattaforma non hanno `PermissionDeclaration` (la sessione della piattaforma
  vale per tutto); le 27 del tenant sì, con il percorso `/{tenant}/…` (allegato A). Codici di
  oggi: `POST` 201; `PUT` 200 con la risorsa; `DELETE` 204; 422 in tre forme (§1); 409 di un
  firmware usato con `{"in_use_by": [...]}`; 507 senza spazio per un firmware.
- **Il pannello apre dal browser tre di queste rotte** (verificato nel codice il 2026-12-12):
  `POST /platform/firmware` (caricamento con `XmlHttpRequest`, `yggdrasil-ui/src/pages/firmware.rs`,
  `UPLOAD_URL`), `POST /platform/firmware/check` (controllo preventivo, `CHECK_URL`) e
  `GET /platform/backup/file/{nome}` (link «Scarica», `pages/backup.rs`, parte b). Tutto il resto
  del pannello e la TUI passano per server function e `services::*`.
- **Due testi della TUI** nominano rotte REST che 8a toglie:
  `yggdrasil_ui::phones::TUI_SOURCE_READ_ONLY` (`PUT /{slug}/phone-files/{vendor}/{model}`) e
  `TUI_UPLOAD_ELSEWHERE` (`POST /platform/firmware`).
- **Servizi**: `services::phones` (telefoni, tasti, modelli, impostazioni, token, directory,
  sconosciuti, file personalizzati, firmware del tenant, provisioning di piattaforma),
  `services::firmware` (libreria), `services::tftp`. Le scritture del tenant prendono l'attore
  come stringa (`user: &str`) e scrivono già l'audit (`services::audit`); quelle della
  piattaforma prendono `PlatformCtx { admin, ip }` e scrivono `services::platform_audit`.
- **Errori della v1 che 8a deve completare** (`api_v1/error.rs`): `KeyErrors` e
  `TemplateErrors` diventano 422 con un messaggio generico e perdono le righe; `NoSpace` (507) e
  `RenderBusy` (503) diventano `internal` con «Errore interno.».
- **Test Rust** che usano i router di 8a: 5 file più gli inventari (§25).
- **End-to-end**: righe grezze di `packaging/test/in-container-test.sh` con percorsi di 8a (grep
  del 2026-12-12, commenti e testi dei `check` compresi): 16o 45, 16p 23, 16q 56, 16r 16, 16s 46,
  16v 35 (221 righe); in più il filtro dell'OpenAPI della f4a (§26). `packaging/dev/demo-provision.sh`
  e `run-demo.sh` non usano rotte di 8a (la demo semina il provisioning con `mongosh`).
- **Ambiente**: la macchina gira sul kernel 7.3.5 con i moduli del 7.3.8 (`nft_redir` non si
  carica): la 16s, che 8a converte, non gira finché la macchina non riparte (§26.3).

## 6. Divisione del pezzo 8

Conteggio: 59 rotte vecchie (38 di 8a, 21 di 8b), circa 40 rotte v1 per 8a e circa 25 per 8b
con la documentazione: oltre le ~60 rotte di un piano solo, come il pezzo 7. Taglio
**[scelta del redattore]**: per file del codice, non per «tenant contro piattaforma», così ogni
parte toglie file interi e i task non si contendono un modulo:
- 8a prende tutto `provisioning/rest.rs` e `tftp/rest.rs`, comprese le sei rotte di piattaforma
  del provisioning e dei firmware e le due del TFTP: sono la configurazione dei telefoni vista
  dalla piattaforma;
- 8b prende `security/rest.rs`, `backup/rest.rs` e `sip_tls/rest.rs`, la pagina della
  documentazione e la pulizia finale di `app.rs`.

## 7. Regole comuni

Valgono tutte le regole del §6 della spec di 7a e del §6 della spec di 7b, con queste
precisazioni per 8a:

- **Identificatori nel percorso**: `mac` dei telefoni e degli sconosciuti in qualunque forma che
  `Mac::parse` accetta (`805ec0aa1601`, `80:5e:c0:aa:16:01`, `80-5E-…`); nelle risposte la forma
  di oggi (`80:5e:c0:aa:16:01`). `vendor` e `model` come oggi (`yealink`, `T54W`). Un MAC non
  valido nel percorso è 404 `not_found` (come un telefono che non c'è) **[scelta del redattore]**.
- **Tipi v1 propri** solo dove la risposta di oggi non va bene per la v1 **[scelta del
  redattore]**: `PhoneDetail` annida la riga (`phone: PhoneRow`) e diventa `PhoneView` piatto;
  `EntryRow` della libreria espone `short_id` e diventa `FirmwareEntryView` con `id`;
  `FirmwareDefaults` (mappa `"<vendor>/<modello>"`) diventa una collezione di
  `FirmwareDefaultView { vendor, model, version }`; `TftpView` non è serializzabile e la vista
  JSON di oggi (`StatusJson`) diventa `TftpSettingsView`. Gli altri tipi del servizio
  (`PhoneRow`, `PhoneKeysView`, `TemplateRow`, `ModelRow`, `ProvisioningView`,
  `DirectorySettingsView`, `UnknownRow`, `FileTemplateRow`, `FileTemplateView`, `FirmwareRow`,
  `PlatformProvisioning`) hanno già date RFC 3339 (`date` di `services::phones`), nessun `_id` e
  nessun segreto fuori dalle regole di oggi: entrano nella v1 come sono, con `ToSchema` (il Task
  1 lo verifica campo per campo e, se trova un `_id` o una data in millisecondi, introduce il tipo
  v1).
  *Nota del 2026-12-13 (revisione finale, M3):* `TftpView` ha in realtà un `Serialize` scritto a
  mano (Task 1); la v1 usa comunque `TftpSettingsView`, con `since` in RFC 3339.
- **`PATCH` dove oggi c'è un `PUT` che sostituisce**: telefono, impostazioni del provisioning,
  impostazioni della directory, provisioning di piattaforma, TFTP, voce della libreria. Restano
  `PUT` le sotto-risorse che si sostituiscono intere e hanno la forma di oggi: tasti del
  telefono, modello dei tasti, file personalizzato, scelta del firmware del tenant, firmware
  predefinito di un modello (regola delle sotto-risorse del §6.2 di 7a) **[scelta del
  redattore]**.
- **`PUT` di un oggetto identificato da `{vendor}/{model}`** (modello dei tasti, file
  personalizzato, scelta del firmware, predefinito): crea o sostituisce, sempre 200 con
  l'oggetto, come oggi **[scelta del redattore]**.
- **Segreti in lettura**: l'URL di provisioning e gli URL d'esempio della directory con il token
  solo per chi ha `Phones: Scrittura` (`V1Caller::permits`), mascherati come oggi per gli altri;
  sorgente dei file personalizzati solo con `Scrittura`; anteprime con password e token
  mascherati. Ogni risposta che porta un token, una sorgente o un'anteprima ha
  `Cache-Control: no-store`, come oggi.
- **Rotte della piattaforma**: estrattore `V1Platform` (solo la sessione della piattaforma), una
  `PlatformRoute` per rotta, nessun 429 (nessun Bearer). Le scritture costruiscono il
  `PlatformCtx` con l'IP del `ClientAddr`; senza `ClientAddr` 403 `forbidden`, come
  `require_client_addr` oggi (succede solo nei test) **[scelta del redattore]**. Un aiuto
  `V1Platform::ctx_for_write(&parts)` (nome a chi costruisce) lo fa in un punto solo.
- **File**: il firmware si carica come corpo grezzo (`application/octet-stream`) con i metadati
  nella query, come oggi e come il precedente dei file di 7b; nessun multipart.
- **Elenchi** paginati in memoria con `paginate` (Ruling 6 di 7a), ordine di oggi, chiave con lo
  stesso ordine lessicale; il Task 1 verifica l'ordine di ogni elenco di oggi.

## 8. Telefoni (`Phones`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/phones` | `GET /api/v1/phones` | Phones: Elenco |
| `POST /{t}/phones` | `POST /api/v1/phones` | Phones: Scrittura |
| `GET /{t}/phones/{mac}` | `GET /api/v1/phones/{mac}` | Phones: Lettura |
| `PUT /{t}/phones/{mac}` | `PATCH /api/v1/phones/{mac}` | Phones: Scrittura |
| `DELETE /{t}/phones/{mac}` | `DELETE /api/v1/phones/{mac}` | Phones: Scrittura |
| `GET /{t}/phones/{mac}/preview` | `GET /api/v1/phones/{mac}/preview` | Phones: Lettura (file personalizzato solo con Scrittura) |
| `GET /{t}/phones/{mac}/keys` | `GET /api/v1/phones/{mac}/keys` | Phones: Lettura |
| `PUT /{t}/phones/{mac}/keys` | `PUT /api/v1/phones/{mac}/keys` | Phones: Scrittura |

- **Elenco**: `PhoneRow` (`mac`, `vendor`, `model`, `extension`, `label`, `last_fetch_at`,
  `last_fetch_ip`, `last_fetch_scheme`, `last_directory_at`), ordine di oggi; filtri `q` (MAC o
  etichetta, senza distinguere maiuscole), `vendor`, `model`, `extension`; un `vendor` sconosciuto
  422 su `vendor`.
- **Dettaglio**: `PhoneView` = i campi di `PhoneRow` più quelli di `PhoneDetail` (`transport`,
  `last_fetch`, `last_refused`, `warnings`, `lines`, `extra_lines`, `expansion_modules`,
  `overrides`, `effective`, `keys_source`, `file_template`, `firmware`, `last_directory`,
  `directory`), allo stesso livello.
- **`POST`**: `mac`, `vendor`, `model` obbligatori; `extension`, `transport` (predefinito `udp`),
  `label`, `extra_lines`, `expansion_modules`, `overrides` facoltativi; 201 con `PhoneView`.
  Errori del servizio di oggi: MAC non valido o modello fuori catalogo 422 sul campo; MAC già
  nell'inventario o interno con tutti i telefoni già assegnati 409 `conflict` con il messaggio
  del dominio (Ruling 6).
- **`PATCH`**: ogni campo del `POST` salvo `mac` (un `mac` nel corpo è 422: il MAC non cambia,
  come l'identificatore di ogni risorsa v1); `extension` e `label` con `null` che toglie;
  `extra_lines` e `overrides` interi; `{}` 422. Servizio nuovo `phones::patch` che legge il
  telefono, unisce, valida e scrive con `update` una volta. Cambiare `vendor` o `model` passa
  dalle stesse regole di oggi (tasti e linee validati sul modello nuovo).
- **`DELETE`** 204.
- **Anteprima**: `text/plain; charset=utf-8`, `Cache-Control: no-store`, password e token
  mascherati; il file personalizzato del modello entra solo con `Phones: Scrittura` (Ruling 14
  della Fase 3), con `Lettura` il file generato. Render occupato 503 `unavailable` con
  `Retry-After: 5`.
- **Tasti**: `GET` → `PhoneKeysView` (`mode`, `keys`, `effective`, `warnings`); `PUT` con
  `{"mode": "inherit"}` o `{"mode": "custom", "keys": [...]}` (forma di oggi), 200 con la vista;
  tasti non validi 422 `validation` con `rows` (§19).

## 9. Catalogo e modelli dei tasti (`Phones`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/phones/models` | `GET /api/v1/phone-models` | Phones: Elenco |
| `GET /{t}/phone-templates` | `GET /api/v1/phone-templates` | Phones: Lettura |
| `GET /{t}/phone-templates/{vendor}/{model}` | `GET /api/v1/phone-templates/{vendor}/{model}` | Phones: Lettura |
| `PUT /{t}/phone-templates/{vendor}/{model}` | `PUT /api/v1/phone-templates/{vendor}/{model}` | Phones: Scrittura |
| `DELETE /{t}/phone-templates/{vendor}/{model}` | `DELETE /api/v1/phone-templates/{vendor}/{model}` | Phones: Scrittura |

- **Catalogo**: `ModelRow` (`vendor`, `model`, `kind`, `lines`, `keys`, `line_keys`,
  `expansion`), ordine del catalogo di oggi; filtri `vendor` e `kind`. Percorso proprio
  `/api/v1/phone-models` invece di `/phones/models`: sotto `/phones/` il segmento è un MAC
  **[scelta del redattore]**.
- **Modelli dei tasti**: elenco `TemplateRow` (`vendor`, `model`, `keys`, `phones`) per
  `vendor/model`, filtro `vendor`; dettaglio con la forma di oggi (`vendor`, `model`, `keys` e
  quanto il servizio dà), 404 se il modello del tenant non c'è o se il modello è fuori catalogo;
  `PUT {"keys": [...]}` 200; `DELETE` 204 (404 se non c'è).

## 10. Impostazioni del provisioning e token (`Phones`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/provisioning` | `GET /api/v1/provisioning` | Phones: Lettura (token solo con Scrittura) |
| `PUT /{t}/provisioning` | `PATCH /api/v1/provisioning` | Phones: Scrittura |
| `POST /{t}/provisioning/token` | `POST /api/v1/provisioning/token` | Phones: Scrittura |

- **Risorsa** `ProvisioningView` di oggi: `url`, `url_masked`, `tftp_url`, `dhcp`, `enabled`,
  `previous_until`, `sip_host`, `resync_min`, `language`, `networks`, `timezone`,
  `time_format`, `ringtone`. `Cache-Control: no-store`.
- **`PATCH`**: `sip_host` (`null` = quello della piattaforma), `resync_min`, `language`,
  `networks` (lista intera), `timezone` (`null` = fuso del tenant), `time_format` (`null` = il
  file non lo scrive), `ringtone`. Oggi `sip_host`, `resync_min`, `language` e `networks` sono
  obbligatori nel `PUT`: nella v1 il campo assente resta **[scelta del redattore]**. Servizio
  nuovo `phones::patch_settings` sopra `save_settings`. 200 con la risorsa (token come la
  lettura, cioè in chiaro: chi scrive ha `Scrittura`).
- **Rotazione**: corpo facoltativo `{"immediate": bool}` (assente = `false`, periodo di grazia
  del token precedente); un corpo che non è JSON o ha campi sconosciuti 422 su `immediate`
  **[scelta del redattore]** (oggi `Invalid` con il testo di serde: nella v1 un testo nostro);
  200 con la risorsa.

## 11. Directory per i telefoni (`Phones`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/provisioning/directory` | `GET /api/v1/provisioning/directory` | Phones: Lettura (token negli URL d'esempio solo con Scrittura) |
| `PUT /{t}/provisioning/directory` | `PATCH /api/v1/provisioning/directory` | Phones: Scrittura |

- Risorsa `DirectorySettingsView` di oggi (`enabled`, `extensions`, `shared`, `personal`,
  `max_entries`, `refresh_min`, `outside_prefix`, `updated_at`, `updated_by`,
  `json_url_example`, `url_masked`, `formats`, `plain_http`), `Cache-Control: no-store`.
- **`PATCH`**: ogni campo di `DirectorySettingsInput`; oggi il `PUT` sostituisce e un campo
  assente torna al predefinito: nella v1 il campo assente resta. Servizio nuovo
  `phones::patch_directory_settings` sopra `save_directory_settings`. 422 con `field` dell'errore
  unico al posto di `{"field", "message"}`.
- `updated_by` resta il nome che il servizio scrive (l'id dell'utente o `applicazione:<id>`).

## 12. Telefoni sconosciuti (`Phones`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/provisioning/unknown` | `GET /api/v1/provisioning/unknown` | Phones: Lettura |
| `DELETE /{t}/provisioning/unknown/{mac}` | `DELETE /api/v1/provisioning/unknown/{mac}` | Phones: Scrittura |

`UnknownRow` di oggi (`mac`, `vendor_hint`, `model_hint`, `ip`, `user_agent`, `first_seen`,
`last_seen`, `count`), ordine di oggi, filtro `vendor` (sul suggerimento). `DELETE` 204, 404 se
non c'è.

## 13. File personalizzati (`Phones`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/phone-files` | `GET /api/v1/phone-files` | Phones: Lettura |
| `GET /{t}/phone-files/{vendor}/{model}` | `GET /api/v1/phone-files/{vendor}/{model}` | Phones: Scrittura |
| `PUT /{t}/phone-files/{vendor}/{model}` | `PUT /api/v1/phone-files/{vendor}/{model}` | Phones: Scrittura |
| `DELETE /{t}/phone-files/{vendor}/{model}` | `DELETE /api/v1/phone-files/{vendor}/{model}` | Phones: Scrittura |
| `POST /{t}/phone-files/{vendor}/{model}/preview` | `POST /api/v1/phone-files/{vendor}/{model}/preview` | Phones: Scrittura |

- **Elenco** `FileTemplateRow` (`vendor`, `model`, `mode`, `updated_at`, `error`, `phones`),
  senza sorgente, filtro `vendor`.
- **Dettaglio** `FileTemplateView` con la sorgente, solo con `Scrittura` (la sorgente può
  contenere segreti scritti a mano), `Cache-Control: no-store`.
- **`PUT`** `{"mode": "extra" | "replace", "source": "..."}` → 200 `{template, warnings}` come
  oggi; file non valido 422 `validation` con `rows` `[{"line", "message"}]` (messaggi già
  ripuliti dal servizio).
- **Anteprima** `{"mode", "source", "mac"?}` → 200 `{text, errors, warnings}`: gli errori di un
  file in prova sono il risultato dell'anteprima, non un errore della richiesta, come oggi;
  `mac` non valido 422 su `mac`; render occupato 503 `unavailable` con `Retry-After: 5`.
- Il `Debug` dei corpi non mostra la sorgente (come `FilePreviewBody` di oggi).

## 14. Firmware del tenant (`Phones`)

| Rotta di oggi | Rotta v1 | Permesso |
|---|---|---|
| `GET /{t}/firmware` | `GET /api/v1/firmware` | Phones: Lettura |
| `PUT /{t}/firmware/{vendor}/{model}` | `PUT /api/v1/firmware/{vendor}/{model}` | Phones: Scrittura |

`FirmwareRow` di oggi (`vendor`, `model`, `platform_default`, `choice`, `effective`, `source`,
`warning`, `available`, `phones`, `outdated`), ordine del catalogo, filtri `vendor` e `outdated`
(`true`: solo modelli con telefoni da aggiornare). `PUT` con `{"type": "platform"}`,
`{"type": "off"}` o `{"type": "version", "version": "…"}` → 200 con la riga; versione assente
dalla libreria per il modello 422 su `version`; Fanvil 422 su `vendor` (errori del dominio di
oggi).

## 15. Provisioning di piattaforma e TFTP (sessione della piattaforma)

| Rotta di oggi | Rotta v1 |
|---|---|
| `GET /platform/provisioning` | `GET /api/v1/platform/provisioning` |
| `PUT /platform/provisioning` | `PATCH /api/v1/platform/provisioning` |
| `GET /platform/tftp` | `GET /api/v1/platform/tftp` |
| `PUT /platform/tftp` | `PATCH /api/v1/platform/tftp` |

- **Provisioning**: risorsa `PlatformProvisioning` (`public_url`, `sip_host`,
  `allow_plain_http`). `PATCH`: `public_url` e `sip_host` con `null` che toglie,
  `allow_plain_http`; oggi il `PUT` mette `allow_plain_http: false` e toglie gli URL assenti,
  nella v1 il campo assente resta. Servizio nuovo `phones::patch_platform` sopra
  `save_platform`; voce `provisioning.settings.set` di oggi con i campi cambiati.
- **TFTP**: risorsa `TftpSettingsView` = la forma JSON di oggi (`enabled`, `port`, `status`:
  `listening`, `error`, `since`, `transfers`, `refused_untrusted`; `since` RFC 3339 se oggi non
  lo è). `PATCH` con `enabled` e `port`; porta fuori da 1024-65535, 5060 o 5061 422 su `port`
  (regole di oggi). Servizio `tftp::tftp_set` con i valori uniti dal handler (due campi: niente
  servizio nuovo). La risposta del `PATCH` porta lo stato riletto dopo il riavvio del listener,
  come oggi.

## 16. Libreria dei firmware (sessione della piattaforma)

| Rotta di oggi | Rotta v1 |
|---|---|
| `GET /platform/firmware` | `GET /api/v1/platform/firmware` (elenco) e `GET /api/v1/platform/firmware-storage` (spazio) |
| `POST /platform/firmware` (corpo grezzo) | `POST /api/v1/platform/firmware`; la vecchia resta rotta del pannello (§17) |
| `POST /platform/firmware/check` | `POST /api/v1/platform/firmware/check`; la vecchia resta rotta del pannello |
| — | `GET /api/v1/platform/firmware/{id}` (nuova, completa la risorsa) |
| `PUT /platform/firmware/{short_id}` | `PATCH /api/v1/platform/firmware/{id}` |
| `DELETE /platform/firmware/{short_id}` | `DELETE /api/v1/platform/firmware/{id}` |
| `GET /platform/firmware/defaults` | `GET /api/v1/platform/firmware-defaults` |
| `PUT /platform/firmware/defaults/{vendor}/{model}` | `PUT /api/v1/platform/firmware-defaults/{vendor}/{model}` |

- **Voce** `FirmwareEntryView`: `id` (lo `short_id` di oggi), `sha256`, `vendor`, `models`,
  `version`, `file_name`, `size`, `uploaded_at` (RFC 3339), `note`, `file_present`, `used_by`.
  Elenco nell'ordine di oggi, filtri `vendor` e `model`. `GET …/{id}` 404 se non c'è.
- **Spazio**: `GET /api/v1/platform/firmware-storage` → `{"total_size", "quota"}` (i due campi
  di `LibraryView` che un elenco a pagine non porta, come `used_bytes` di 7b) **[scelta del
  redattore]**.
- **Caricamento**: query `vendor`, `version`, `models` (separati da virgole, come oggi),
  `file_name`, `sha256`?, `note`?; corpo grezzo `application/octet-stream` letto in streaming,
  senza `DefaultBodyLimit` (unica rotta v1 senza: il limite è del servizio), 201 con la voce.
  Esiti del servizio di oggi: dati non validi 422 sul campo, `Content-Length` oltre il limite 413
  su `file`, caricamento già in corso o versione già presente 409, spazio insufficiente **507
  `insufficient_storage`** con il messaggio del servizio (§19), SHA-256 diverso 422 su `sha256`.
  Un parametro della query illeggibile 422 sul suo campo (`V1Query`).
  *Nota del 2026-12-13 (revisione finale, M3):* una query illeggibile dà 400 `validation`, come
  ogni `V1Query` della v1, non 422. Il 422 sul campo vale per i valori dei filtri sconosciuti
  (`vendor`, `kind`, `outdated`). «Versione già presente» resta 422 su `version` (Ruling 4 del
  piano), non 409.
- **Controllo preventivo**: stessa query più `size` (byte), nessun corpo → 204, o lo stesso stato
  e lo stesso codice che il caricamento darebbe prima di leggere il corpo. Resta nella v1: a un
  programma serve quanto alla pagina prima di mandare centinaia di MiB **[scelta del redattore]**.
- **`PATCH …/{id}`**: `models` (lista intera, non vuota) e `note` (`null` toglie); `{}` 422.
- **`DELETE …/{id}`** 204; voce usata da predefiniti o scelte dei tenant 409 `in_use` con
  `users` (i testi di `reference_text`, che oggi vanno in `in_use_by`); il file sparito dal disco
  non blocca la cancellazione (come oggi).
- **Predefiniti**: collezione di `FirmwareDefaultView` (`vendor`, `model`, `version`), ordine
  `vendor/model`, solo i modelli con un predefinito; `PUT …/{vendor}/{model}` con
  `{"version": "…" | null}` (`null` toglie il predefinito) → 200 con la vista; modello fuori
  catalogo 404, Fanvil o versione assente 422 (errori di oggi).

## 17. Rotte interne del pannello

Due rotte di oggi le apre il browser della pagina dei firmware e restano **dove sono**, con la
sola sessione della piattaforma, `require_client_addr` e il comportamento di oggi (convenzioni
della scomposizione, ultimo punto; precedenti: §12 della spec del pezzo 2 e §16 della spec di
7b):

| Rotta interna | Chi la usa |
|---|---|
| `POST /platform/firmware` | caricamento con `XmlHttpRequest` della pagina dei firmware, senza `DefaultBodyLimit` |
| `POST /platform/firmware/check` | controllo preventivo della stessa pagina |

Passano in `panel_files.rs`, in un router di piattaforma nuovo (`panel_files::platform_router`,
nome a chi costruisce) con `authenticate_platform_admin` e `require_client_addr`, ciascuna con
il suo `PanelRoute { route, reason }`. Il test `every_panel_route_exists_and_refuses_bearer`
impara le rotte `/platform/…`: con il cookie della piattaforma rispondono come oggi, con un
Bearer valido 401. Il codice comune del caricamento (lettura della query, `upload_params`) sta
in un punto usato da `panel_files.rs` e dalla v1 **[scelta del redattore]**. In 8b il link di
download dei backup si aggiunge a questo router.

## 18. Mappa riassuntiva

38 rotte vecchie: 36 tolte, 2 rotte interne del pannello; 40 rotte v1 (27 del tenant, 13 della
piattaforma).

| Famiglia | Rotte vecchie tolte | Rotte del pannello | Rotte v1 |
|---|---|---|---|
| Telefoni (§8) | 9 | 0 | 8 |
| Catalogo e modelli dei tasti (§9) | 4 (il catalogo è contato nei telefoni) | 0 | 5 |
| Impostazioni e token (§10) | 3 | 0 | 3 |
| Directory (§11) | 2 | 0 | 2 |
| Sconosciuti (§12) | 2 | 0 | 2 |
| File personalizzati (§13) | 5 | 0 | 5 |
| Firmware del tenant (§14) | 2 | 0 | 2 |
| Provisioning di piattaforma e TFTP (§15) | 4 | 0 | 4 |
| Libreria dei firmware (§16) | 5 | 2 | 9 |

Le 9 rotte vecchie dei telefoni comprendono `GET /{t}/phones/models`; le 8 v1 dei telefoni non
comprendono `GET /api/v1/phone-models`, contato nel §9.

## 19. Errori

La tabella del §16 della spec di 7a e del §18 della spec di 7b vale com'è, con in più:

| Caso | Stato e codice |
|---|---|
| Rotta della piattaforma con un Bearer o con la sessione di un tenant | 401 `unauthenticated` |
| Scrittura della piattaforma senza `ClientAddr` | 403 `forbidden` |
| Tasti non validi | 422 `validation`, `rows` = `[{"module", "index", "message"}]` |
| File personalizzato non valido | 422 `validation`, `rows` = `[{"line", "message"}]` |
| MAC già nell'inventario, interno pieno, caricamento in corso, versione già nella libreria | 409 `conflict` con il messaggio del dominio |
| Firmware usato | 409 `in_use` con `users` |
| Firmware oltre il limite | 413 `validation` su `file` |
| Spazio della libreria insufficiente | 507 `insufficient_storage` con il messaggio del servizio |
| Render del file occupato | 503 `unavailable` con `Retry-After: 5` |

Due cambi della mappatura comune `From<ServiceError> for ApiError`, validi per tutta la v1
**[scelta del redattore]**:
- `KeyErrors` e `TemplateErrors` portano le righe in `error.rows` (il campo che oggi usa solo
  `import_rejected`), con i campi di oggi; il messaggio resta quello generico;
- `NoSpace` diventa 507 con il codice nuovo `insufficient_storage` e il messaggio del servizio
  (lo spazio richiesto e quello libero, nessun percorso); `RenderBusy` diventa 503 `unavailable`
  con `Retry-After: 5` (oggi `internal`).
Codice e campo nuovi sono aggiunte compatibili della v1; `ErrorDetail` documenta `rows` per i
tre usi e il codice nuovo nell'elenco.

## 20. Permessi e audit

### 20.1 Permessi

Rotte del tenant: modulo `Phones` con il livello di oggi per ogni operazione (tabelle §8-§14),
una `PermissionDeclaration` con il percorso v1 (`declare!`) per ciascuna. `Phones` si concede
alle applicazioni (`grantable_to_applications`). Il secondo controllo dentro il handler
(`V1Caller::permits(Phones, Scrittura)`) decide token in chiaro e file personalizzato
nell'anteprima, come `check_permission` oggi. Rotte della piattaforma: `V1Platform`, una
`PlatformRoute` ciascuna.

### 20.2 Audit

Nessuna azione nuova: le scritture del tenant scrivono le voci di oggi dei servizi con l'attore
`V1Caller::audit_name()` (`phone.create`, `phone.update`, `phone.delete`, `phone.keys`,
`phone_template.set`, `phone_template.delete`, `provisioning.settings`,
`provisioning.token.rotate`, `provisioning.directory.set`, `provisioning.unknown.delete`,
`phone_file.set`, `phone_file.delete`, `firmware.choice`); quelle della piattaforma le voci di
oggi di `platform_audit` con l'amministratore della sessione e l'IP (`provisioning.settings.set`,
`tftp.settings.set`, `firmware.upload`, `firmware.update`, `firmware.delete`,
`firmware.default`). I servizi nuovi (`patch`, `patch_settings`, `patch_directory_settings`,
`patch_platform`) scrivono la stessa voce della funzione su cui poggiano, una volta. Mai il
token, la sorgente di un file, una password o il contenuto di un firmware.

## 21. Rigenerazione e indice dei telefoni

Le scritture passano dai servizi di oggi, che aggiornano l'indice del provisioning e, dove
serve, rigenerano la configurazione di Asterisk (linee e trasporti dei telefoni). Nessuna
rigenerazione in più: un `PATCH` del telefono ne fa al più una (contatore dei reload nei test,
come 7a). Il Task 1 elenca quali servizi di 8a rigenerano oggi.

## 22. OpenAPI e inventario

- Moduli nuovi in `api_v1/`: `phones.rs` (telefoni, tasti, catalogo, modelli dei tasti),
  `provisioning.rs` (impostazioni, token, directory, sconosciuti), `phone_files.rs` (file
  personalizzati e firmware del tenant), `platform_provisioning.rs` (provisioning di
  piattaforma, TFTP, libreria e predefiniti dei firmware), ciascuno con `ROUTES` e `Doc`,
  aggiunti ad `all_routes()` e a `openapi()` dal Task 1 (moduli vuoti), così i task paralleli
  non toccano `mod.rs`.
- `ToSchema` dietro la feature `openapi` sui tipi del dominio dei telefoni che i corpi usano e
  non l'hanno ancora (`Vendor`, `Transport`, `ExtraLine`, `Key` e i suoi tipi, `PhoneOverrides`,
  `ProvLanguage`, `TimeFormat`, `Ringtone`, `TemplateMode`, `DeviceKind`, `PlatformProvisioning`,
  `FirmwareChoice` e quanto la ricognizione trova), e `ToSchema` diretta sui tipi del server
  (`PhoneRow`, `ProvisioningView`, …), tutto nel Task 1.
- Il corpo grezzo del firmware si documenta con `request_body(content_type =
  "application/octet-stream")` (precedente: il file audio di 7b); l'anteprima con risposta
  `text/plain`.
- `QUERY_FIELDS` impara i filtri nuovi (`vendor`, `model`, `kind`, `extension`, `outdated`,
  `version`, `models`, `file_name`, `sha256`, `note`, `size`) in fondo all'elenco.
- Test d'inventario nuovo `api_v1_provisioning_inventory.rs`: `old_provisioning_routes_gone` (le
  36 rotte tolte, con valori concreti, contro `app_router` con la sessione adatta: mai 2xx, mai
  JSON); `panel_firmware_routes_stay` (le due rotte del §17 con dati veri: un caricamento piccolo
  201 col cookie della piattaforma, 401 con un Bearer); `no_old_tenant_declarations` (nessuna
  `PermissionDeclaration` con un percorso `/{tenant}/…` fuori dalle `PanelRoute` e dalle pagine
  del pannello `/{tenant}/admin/…`: dopo 8a la REST del tenant non esiste più).
- `platform_routes_are_declared_exactly` e `every_v1_route_is_documented_and_vice_versa`
  coprono le rotte nuove senza modifiche; `every_tenant_route_documents_429` salta già
  `/api/v1/platform/`.

## 23. Pannello e TUI

Non cambiano. Verificato nel codice il 2026-12-12: le pagine dei telefoni, dei modelli, del
provisioning, della directory, dei file personalizzati e dei firmware del tenant e della
piattaforma (`ui_phones.rs`, `ui_firmware.rs`, `ui_tftp.rs`, …) chiamano server function e
`services::*`; i soli percorsi REST nel codice del pannello sono le due rotte del §17, che
restano; la TUI passa per `tui_channel`. Unico cambio: i testi `TUI_SOURCE_READ_ONLY` e
`TUI_UPLOAD_ELSEWHERE` di `yggdrasil_ui::phones` nominano le rotte v1
(`PUT /api/v1/phone-files/{vendor}/{model}`, `POST /api/v1/platform/firmware`) invece di quelle
tolte (Ruling 9); i test che li confrontano si aggiornano con loro.

## 24. Servizi

Funzioni nuove accanto a quelle di oggi; le regole restano dove sono:
- `phones::patch(state, ctx, actor, mac, PhonePatch) -> Result<PhoneDetail, ServiceError>`;
- `phones::patch_settings`, `phones::patch_directory_settings`, `phones::patch_platform`, che
  leggono, uniscono, validano con le funzioni di oggi e scrivono una volta;
- un aiuto comune per il caricamento dei firmware (query → `UploadParams`), usato dalla v1 e
  dalla rotta del pannello;
- nessuna funzione nuova in `services::firmware` e `services::tftp`.

## 25. Test Rust da convertire

| File | Cosa usa oggi | Asserzioni (`grep -c assert`, 2026-12-12) | Conversione |
|---|---|---|---|
| `phones_api.rs` | router dei telefoni, tasti, modelli, impostazioni, token, sconosciuti, file | 349 | v1 |
| `directory_http.rs` | `PUT /{t}/provisioning/directory` per preparare i casi | 233 | v1 per la preparazione; le richieste `/_prov/…` restano |
| `firmware_api.rs` | libreria, predefiniti, scelte del tenant | 129 | v1 |
| `tftp_api.rs` | `GET`/`PUT /platform/tftp` | 48 | v1 |
| `ui_firmware.rs` | caricamento dalla rotta REST come la pagina | 33 | rotta del pannello (§17), invariato nel resto |
| `api_v1_inventory.rs` | `PanelRoute` solo del tenant | — | impara le rotte `/platform/…` (§17) |
| `ui_routes_declared.rs`, `tui_channel.rs` | testi della TUI, se li confrontano | — | testi nuovi (§23) |

Regole della conversione: quelle del §22 della spec di 7a; numero di asserzioni per file almeno
quello della linea di base, salvo i casi annotati con il motivo. `security_api.rs`,
`backup_api.rs`, `sip_tls_api.rs` e `ui_backup.rs` restano a 8b.

## 26. Sezioni end-to-end da convertire

### 26.1 Sezioni

| Sezione | Righe grezze | Risorse |
|---|---|---|
| 16o | 45 | provisioning di piattaforma e del tenant, telefoni, sconosciuti, token, TFTP |
| 16p | 23 | telefoni, catalogo, modelli dei tasti, tasti, impostazioni |
| 16q | 56 | file personalizzati, libreria dei firmware, predefiniti, scelte del tenant |
| 16r | 16 | telefoni e provisioning (cifratura e SRTP dei telefoni) |
| 16s | 46 | TFTP, provisioning, telefoni, firmware |
| 16v | 35 | directory, provisioning di piattaforma, telefoni |

Le righe delle stesse sezioni con percorsi di 8b (sicurezza, backup, SIP TLS: 16o 6, 16q 2, 16r
22, 16s 13, 16v 8) restano com'erano. Il Task 1 rifà il conteggio per chiamate (lezione di 7a) e
trova le funzioni d'aiuto che usano percorsi di 8a (dal grep: `pv_url`, `pv_platform`,
`pv_events`, `kp_phone`, `kp_keys`, `fq_upload`, `fq_put_template`, `fq_default`, `fq_choice`,
`fq_check`, `ts_put`, `ts_stato`, `ts_upload`, `ts_phone`, `ts_rest17`, `dv_put`, `dv_detail`,
`pv_phone` e quelle definite dentro le sezioni). In più:
- f4a: il filtro dei prefissi del confronto esatto delle rotte dell'OpenAPI aggiunge i prefissi
  di 8a (`/api/v1/phones`, `/api/v1/phone-models`, `/api/v1/phone-templates`,
  `/api/v1/phone-files`, `/api/v1/provisioning`, `/api/v1/firmware`,
  `/api/v1/platform/provisioning`, `/api/v1/platform/tftp`, `/api/v1/platform/firmware`), o la
  f4a diventa rossa al merge;
- i caricamenti di firmware della 16q che provano la pagina (rotta del pannello) restano come
  sono; quelli che provano la REST passano alla v1.

### 26.2 Regole della conversione

Quelle del §23.2 della spec di 7a e del §25.1 di 7b, più:

| Oggi | v1 |
|---|---|
| `PUT /{t}/phones/{mac}` con tutti i campi | `PATCH /api/v1/phones/{mac}` con i campi che il corpo mandava, senza `mac` |
| `PUT /{t}/phones/{mac}` senza `extra_lines`, `expansion_modules`, `overrides` (tengono il salvato) | `PATCH` senza quei campi (stesso effetto) |
| `PUT /{t}/provisioning` | `PATCH /api/v1/provisioning` con i campi che il corpo mandava |
| `PUT /{t}/provisioning/directory` (campi assenti ai predefiniti) | `PATCH` con **tutti** i campi, quelli che prendevano il predefinito espliciti |
| `PUT /platform/provisioning` (`allow_plain_http` assente = `false`, URL assenti tolti) | `PATCH` con i tre campi espliciti |
| `PUT /platform/tftp` | `PATCH /api/v1/platform/tftp` |
| `PUT /platform/firmware/{short_id}` | `PATCH /api/v1/platform/firmware/{id}` |
| `GET /platform/firmware` → `{entries, total_size, quota}` | `GET /api/v1/platform/firmware?limit=200` per le voci, `GET …/firmware-storage` per lo spazio |
| `GET /platform/firmware/defaults` → mappa | `GET /api/v1/platform/firmware-defaults?limit=200` → `items` |
| `GET /{t}/phones/models` | `GET /api/v1/phone-models?limit=200` |
| 422 `{"errors": [...]}` di tasti e file | 422 con `d["error"]["rows"]` |
| 422 `{"field", "message"}` della directory | `d["error"]["field"]` |
| 409 `{"in_use_by": [...]}` del firmware | 409 `in_use` con `d["error"]["users"]` |
| sessione del tenant (`$acme_cookie`) | aiuto `v1` con la sessione o un token; rotte della piattaforma con `$platform_cookie` |

### 26.3 Dipendenze e 16s

Ogni sezione convertita deve girare con `E2E_SECTIONS` ridotto: il Task 1 cerca le risorse di 8a
preparate da sezioni non dichiarate in `deps` di `e2e_select` (oggi `[16p]=16o`, `[16q]=16p`,
`[16r]=16o`, `[16s]=16o`, `[16v]=16c`) e il piano le dichiara. La 16s non gira sulla macchina di
oggi (kernel 7.3.5 con i moduli del 7.3.8, `nft_redir`): il piano la converte, la prova se la
macchina è ripartita sul kernel giusto (`uname -r` uguale a una cartella di `/lib/modules`), e
altrimenti la segna come non provata nel JOURNAL, come 7a e 7b, e prova le stesse rotte nella
f4i (caso 10) **[scelta del redattore]**.

## 27. Prova end-to-end: sezione f4i

Su debian-12 e alpine-3.22, dopo la `f4h` e prima della 17, con `[f4i]=16c` in `e2e_select`
(tenant acme e beta, amministratore della piattaforma, telefoni SIPp). La f4i rifà da sé il
provisioning di piattaforma che le serve (come la 16v) e lo riporta allo stato trovato alla
fine. Valori liberi nell'intero script il 2026-12-12 (verificati con grep): interni **155** e
**160**; MAC `805ec0aaf401` (Yealink T54W), `000b82aaf402` (Grandstream), `805ec0aaf499` (lo
sconosciuto) e `805ec0aaf403` (il telefono di beta); prefisso `f4i` libero. Versione del
firmware, porta del TFTP e rete fidata del container dei telefoni scelte dal Task 1 fra quelle
libere. Nomi: applicazioni `f4i-app` (`Phones: Scrittura`, `Extensions: Scrittura`) e
`f4i-lettore` (`Phones: Lettura`).

1. **Contratto**: l'OpenAPI ha esattamente le 40 rotte del §18 (confronto esatto sui prefissi di
   8a); con `f4i-lettore` `GET /api/v1/phones` 200 e `POST` 403; senza credenziale 401; una rotta
   vecchia per famiglia (`/acme/phones`, `/acme/phones/models`, `/acme/phone-templates`,
   `/acme/provisioning`, `/acme/provisioning/directory`, `/acme/provisioning/unknown`,
   `/acme/phone-files`, `/acme/firmware`, `GET /platform/provisioning`, `GET /platform/tftp`,
   `GET /platform/firmware`, `GET /platform/firmware/defaults`) non dà più un 2xx né JSON.
2. **Piattaforma solo con la sua sessione**: `GET /api/v1/platform/provisioning` col token di
   `f4i-app` 401, con la sessione di acme 401, con `$platform_cookie` 200.
3. **Telefoni dal token**: interni 155 e 160 creati con `f4i-app`; `POST /api/v1/phones`
   `805ec0aaf401` sull'interno 155 → 201 con una linea; `PATCH` con `label` e
   `overrides.ringtone` → 200 e gli altri campi invariati; `PATCH {"extension": null}` → nessuna
   linea, poi di nuovo 155; `PATCH` con `mac` 422; `PATCH {}` 422; un secondo `POST` dello stesso
   MAC 409 `conflict`; con la sessione di beta lo stesso MAC 409 e il messaggio non nomina acme.
   *Nota del 2026-12-13 (revisione finale, M3; Ruling T1-a):* l'inventario dei MAC è per tenant.
   Lo stesso MAC in beta dà 201, un doppione nello stesso tenant dà 409 `conflict` con il testo
   «Il telefono 80:5e:c0:aa:f4:01 è già nell'inventario», che non nomina altri tenant.
4. **Tasti**: `GET /api/v1/phone-models` ha i sei produttori; `PUT
   /api/v1/phone-templates/yealink/T54W` con un BLF su 160 → 200; i tasti del telefono in
   `inherit` mostrano il BLF in `effective`; `PUT …/keys` `custom` con un tasto non valido → 422
   con `rows` che nomina modulo e indice; ritorno a `inherit`.
5. **Impostazioni e token**: con `f4i-lettore` `GET /api/v1/provisioning` ha `url_masked: true` e
   nessun token; `PATCH` con `time_format: "h12"` e `ringtone: "ring2"` → 200, `resync_min` e
   `networks` invariati; il file del telefono scaricato da `/_prov/<token>/…` (come la 16v) ha
   la suoneria e il formato dell'ora; `POST /api/v1/provisioning/token` senza corpo → 200 con
   `previous_until`; il vecchio URL vale ancora nel periodo di grazia; il token non compare nel
   log del servizio né nell'audit.
6. **Directory**: `PATCH /api/v1/provisioning/directory {"enabled": true, "personal": false}` →
   200 e `max_entries`, `refresh_min`, `outside_prefix` invariati (con il `PUT` di oggi sarebbero
   tornati ai predefiniti); `max_entries: 0` 422 su `max_entries`; il telefono scarica la
   directory (`/_prov/<token>/dir/<mac>/…`) con l'interno 160.
7. **Sconosciuti**: una richiesta del file per `805ec0aaf499` → il MAC compare in `GET
   /api/v1/provisioning/unknown`; `DELETE` 204; di nuovo 404.
8. **File personalizzati**: `PUT /api/v1/phone-files/yealink/T54W` con un errore di sintassi →
   422 con `rows` che nomina la riga; corretto → 200; `POST …/preview` con il MAC → 200 con il
   testo; `GET` con `f4i-lettore` 403; l'anteprima del telefono con `f4i-lettore` non ha la
   riga del file personalizzato, con `f4i-app` sì; la sorgente non compare nel log né
   nell'audit.
9. **Firmware**: con `$platform_cookie` `POST /api/v1/platform/firmware/check` con `size` → 204;
   caricamento di un file generato di 1 MiB → 201 con `id`; `GET
   /api/v1/platform/firmware-storage` mostra `total_size` cresciuto; `PATCH` della nota → 200;
   `PUT /api/v1/platform/firmware-defaults/yealink/T54W` con la versione → 200; con `f4i-app`
   `GET /api/v1/firmware?vendor=yealink` ha la versione effettiva per T54W; `DELETE` della voce →
   409 `in_use` con `users`; `PUT …/firmware-defaults/yealink/T54W {"version": null}` → `DELETE`
   204. La rotta del pannello `POST /platform/firmware` col cookie della piattaforma carica
   ancora (201) e con il token di `f4i-app` dà 401; la voce caricata dal pannello si toglie.
10. **Provisioning di piattaforma e TFTP**: `PATCH /api/v1/platform/provisioning` con il solo
    `allow_plain_http` lascia `public_url` com'era; `PATCH /api/v1/platform/tftp {"port": 5060}`
    → 422 su `port` e niente cambia; `PATCH {"enabled": true, "port": <porta libera>}` → 200 con
    `status.listening: true`; il container dei telefoni scarica il file di `805ec0aaf401` in TFTP
    sulla porta scelta (aiuto `ts_get` della 16s, senza il reindirizzamento della 69); TFTP
    riportato com'era.
11. **Tenant**: `Yggdrasil-Tenant: beta` col token di acme 403 `tenant_mismatch`; con la sessione
    di beta `GET /api/v1/phones/805ec0aaf401` 404.
12. **Audit e riservatezza**: voci `phone.create`, `phone.update`, `phone.keys`,
    `phone_template.set`, `provisioning.settings`, `provisioning.token.rotate`,
    `provisioning.directory.set`, `phone_file.set`, `firmware.choice` con attore
    `applicazione:<id>`; `firmware.upload`, `firmware.default`, `tftp.settings.set`,
    `provisioning.settings.set` con l'amministratore della piattaforma; token, password SIP,
    sorgente del file e testo delle librerie assenti dal log del servizio e dall'audit.
13. **Pulizia** in ordine inverso alle dipendenze (scelta del firmware, voce della libreria, file
    personalizzato, modello dei tasti, telefoni di acme e di beta, interni, impostazioni del
    provisioning e della directory riportate, provisioning di piattaforma e TFTP riportati),
    ognuna con il suo `check`, così una sezione rilanciata riparte pulita.

## 28. Perimetro della parte b (pezzo 8b)

Spec e piano propri dopo il merge di 8a; questa sezione fissa cosa contiene e i requisiti che la
sua spec non può cambiare.

### 28.1 Rotte vecchie

21 rotte (allegato A): `security/rest.rs` 12 (reti fidate e bloccate, accesso ai servizi,
blocchi con storico, eventi del rilevamento, regole, controllo), `backup/rest.rs` 6 (stato,
impostazioni, esecuzione, download, cancellazione, ripristino di un tenant), `sip_tls/rest.rs`
3 (stato, accensione con riavvio confermato, ricarica della coppia). `GET
/platform/backup/file/{nome}` resta anche come rotta interna del pannello (link «Scarica» di
`pages/backup.rs`) nel router di piattaforma di `panel_files.rs`; la v1 ha il suo download.
Sezioni end-to-end: 16m 30 righe grezze, 16n 15, 16o 6, 16q 2, 16r 22, 16s 13, 16t 4, 16u 4,
16v 8, f4b 2 (grep del 2026-12-12); test Rust `security_api.rs` (155 asserzioni),
`backup_api.rs` (124), `sip_tls_api.rs` (145), `ui_backup.rs` (68). Prova nuova **f4j**.

### 28.2 Decisioni già prese per 8b

- Tutte sotto `/api/v1/platform/security/…`, `/api/v1/platform/backup…`,
  `/api/v1/platform/sip-tls…` con `V1Platform`; il controllo anti-chiusura fuori resta del
  servizio, con l'IP del `ClientAddr` (403 senza, come oggi).
- I nomi italiani dei percorsi e dei campi del backup (`impostazioni`, `esegui`, `ripristina`,
  `nome`, `tipo`, …) passano all'inglese della v1; i valori del dominio (`fidata`, `bloccata`,
  `tutti`, `solo_fidate`) restano com'erano (regola 6.1 di 7a).
- Date dei blocchi e degli eventi RFC 3339 al posto dei secondi Unix.
- `require_client_addr` passa da `security/rest.rs` a `panel_files.rs` (o a un modulo comune).
- **Cancellazione del router vecchio**: alla fine di 8b `app.rs` monta solo login e logout del
  tenant e della piattaforma, `/healthz`, `panel_files` (tenant e piattaforma), il router
  pubblico dei telefoni (`/_prov/…`), `api_v1::router` e `ui::router`; i file `security/rest.rs`,
  `backup/rest.rs`, `sip_tls/rest.rs` non esistono più. Un test d'inventario prova che ognuna
  delle rotte vecchie tolte dai pezzi 7a, 7b, 8a e 8b (71, 60, 36 e 20: le liste dei loro test
  d'inventario) non risponde come API, e che ogni `PermissionDeclaration` è una rotta v1, una pagina del
  pannello, una server function o una `PanelRoute`.
- Trunk per IP e tenant della piattaforma restano fuori (Ruling 3).

### 28.3 Pagina della documentazione: requisiti vincolanti

Decisi dall'utente; la spec di 8b sceglie solo i dettagli che qui non ci sono.

- **`GET /api/v1/docs`**, pubblica come `/api/v1/openapi.json`: documentazione interattiva della
  v1 con **Scalar** (`@scalar/api-reference`, licenza MIT) sopra `/api/v1/openapi.json`.
- **Self-hosted**: il bundle JS di Scalar è vendorizzato nel repository (con il suo
  `package.json` e la licenza), con la **versione fissata** e lo SHA-256 registrati, servito dal
  binario (`include_bytes!`) da un percorso sotto `/api/v1/docs/…` con la versione nel nome e una
  cache lunga; **nessun CDN**, nessuna risorsa esterna.
- **Licenza verificata** nel `package.json` del bundle (`"license": "MIT"`), con un test Rust che
  la legge dal file vendorizzato; uno script di `packaging/dev/` rifà il vendoring da un
  tarball di npm con la versione e lo SHA-256 fissati.
- Configurazione di Scalar con **`withDefaultFonts: false`** e **senza `proxyUrl`**; nessuna
  funzione che chiama servizi esterni.
- **Prove solo con il Bearer**: l'autenticazione preferita è lo schema `bearer`; le richieste di
  prova partono senza cookie (`credentials: "omit"`, imposto dallo script d'avvio della pagina
  sopra `fetch`, qualunque cosa faccia il bundle), così la sessione del pannello non entra mai in
  una prova fatta dalla pagina.
- **Tema con le variabili CSS del pannello** (`style/theme.css`: `--background`,
  `--foreground`, `--primary`, `--muted`, `--border`, `--radius`, `--font-sans`, anche nel tema
  scuro `.dark`) mappate sulle variabili `--scalar-*`.
- **Sicurezza della pagina**: `Content-Security-Policy` stretta (`default-src 'none'`, script e
  stili solo da `'self'` salvo quanto il bundle richiede e la spec di 8b giustifica,
  `connect-src 'self'`, `frame-ancestors 'none'`), nessuno script in linea con dati della
  richiesta.
- **Ripiego**: se la licenza o il bundle di Scalar non passano la verifica, **Swagger UI 5**
  (`swagger-ui-dist`, Apache-2.0) con le stesse regole (vendorizzato, versione fissata, nessun
  CDN, `withCredentials: false` e richieste senza cookie, tema del pannello).
- Le rotte della pagina e del bundle sono eccezioni dichiarate dell'inventario dell'OpenAPI,
  come `/api/v1/openapi.json`; la f4j le prova (200, `Content-Type`, CSP, nessun URL esterno nella
  pagina e nel bundle servito).
- Il pannello non cambia: al più un link alla pagina, con componenti rust-ui, se la spec di 8b lo
  vuole.

### 28.4 Conteggio previsto

21 rotte vecchie: 20 tolte, 1 rotta interna del pannello; circa 22 rotte v1 della piattaforma
più 2-3 rotte della pagina della documentazione. La spec di 8b fissa il numero esatto.

## 29. Documenti

README (sezione API: telefoni e provisioning nella v1, firmware come corpo grezzo, errori con
`rows`, `insufficient_storage`, rotte della piattaforma; elenco delle rotte vecchie tolte; la REST
del tenant non c'è più), packaging/README (`f4i`, conversioni), JOURNAL, STATE (prossima azione:
spec e piano del pezzo 8b), roadmap (Fase 4: pezzo 8a chiuso), scomposizione (nota datata: 8a
chiuso).

## 30. Lasciato a chi costruisce

Disposizione interna dei moduli `api_v1/*`, nomi delle strutture dei corpi e degli aiuti,
ordine dei campi nelle risposte, testi esatti dei messaggi nuovi, nomi dei test non elencati nel
piano, forma degli aiuti della shell, valori liberi che il Task 1 sceglie (versione del firmware,
porta del TFTP, rete fidata).

## 31. Approcci considerati

### 31.1 Come dividere il pezzo 8

| | Cosa | Contro |
|---|---|---|
| A | una spec sola | circa 65 rotte v1, oltre la soglia di un piano |
| B | tenant in 8a, tutta la piattaforma in 8b | `provisioning/rest.rs` diviso fra due piani; la libreria dei firmware separata dalle scelte del tenant che la usano |
| **C** | per file: provisioning (tenant e piattaforma) e TFTP in 8a; sicurezza, backup, SIP TLS, documentazione e pulizia in 8b | 8a tocca anche rotte della piattaforma |

Scelta: **C**.

### 31.2 Libreria dei firmware: totale e quota

| | Cosa | Contro |
|---|---|---|
| A | `GET /api/v1/platform/firmware` come oggetto con `entries`, `total_size`, `quota` | non è una collezione a pagine come le altre |
| **B** | elenco a pagine più `GET …/firmware-storage` | una rotta in più |
| C | totale e quota negli header | invisibili ai client generati |

Scelta: **B** (precedente: `used_bytes` delle registrazioni in 7b).

### 31.3 Dettaglio degli errori di tasti e file

| | Cosa | Contro |
|---|---|---|
| A | messaggio generico come oggi nella v1 | il client non sa quale tasto o riga correggere |
| **B** | righe in `error.rows`, campo già nello schema | `rows` ha tre forme secondo il codice |
| C | campo nuovo `errors` | uno schema in più per lo stesso concetto |

Scelta: **B**.

## 32. Scelte prese in autonomia

1. Ruling: il pezzo 8 si divide in 8a e 8b per file del codice (provisioning e TFTP in 8a;
   sicurezza, backup, SIP TLS, documentazione e pulizia del router in 8b) — 59 rotte vecchie e
   circa 65 v1 superano un piano, e il taglio per file toglie moduli interi senza contese fra i
   task — costo: 8a porta anche 13 rotte della piattaforma; se 8a fosse troppo grande per un
   piano, la libreria dei firmware passa a 8b senza toccare il resto.
2. Ruling: la pagina `/api/v1/docs` sta in 8b, con i requisiti dell'utente fissati qui (§28.3)
   — è indipendente dalle risorse di 8a, e l'esempio di divisione dell'utente la metteva lì —
   costo: la documentazione interattiva arriva con 8b.
3. Ruling: approvazione dei trunk per IP e gestione dei tenant dalla piattaforma fuori dalla v1
   del pezzo 8 — oggi non hanno rotte REST, e l'uscita della fase chiede che non resti REST di
   gestione, non che ogni pagina del pannello abbia una rotta — costo: un integratore della
   piattaforma non crea tenant né approva trunk da API fino al pezzo che li aggiunge (backlog
   della Fase 11).
4. Ruling: `POST /platform/firmware` e `POST /platform/firmware/check` restano rotte interne del
   pannello in `panel_files.rs`, la v1 ha le sue — la pagina li apre con un `XmlHttpRequest`, e il
   pannello non passa per la v1 (decisione 3 della scomposizione) — costo: due rotte con la
   sessione della piattaforma accanto alla v1.
5. Ruling: `PATCH` per telefono, impostazioni, directory, provisioning di piattaforma, TFTP e
   voce della libreria; `PUT` per tasti, modelli dei tasti, file personalizzati, scelta del
   firmware e predefiniti — regola delle sotto-risorse di 7a; i `PUT` di oggi azzerano campi —
   costo: un client che cambia un solo tasto manda la lista intera.
6. Ruling: MAC già presente (anche in un altro tenant) e interno pieno restano 409 `conflict` con
   il messaggio del dominio, non `duplicate` — il servizio usato dal pannello dà `Conflict`, e un
   `duplicate` con `field` direbbe solo «c'è già» come oggi — costo: un client distingue i due
   casi solo dal testo.
7. Ruling: `/api/v1/phone-models` invece di `/api/v1/phones/models` — sotto `/phones/` il
   segmento è un MAC, e un percorso proprio non ha ambiguità nell'OpenAPI — costo: nessuno.
8. Ruling: le scritture della piattaforma senza `ClientAddr` danno 403, come
   `require_client_addr` oggi — l'IP serve all'audit e, in 8b, all'anti-chiusura fuori — costo:
   un test senza lo strato del client va scritto con lo strato.
9. Ruling: i testi `TUI_SOURCE_READ_ONLY` e `TUI_UPLOAD_ELSEWHERE` nominano le rotte v1 — un
   aiuto che indica una rotta tolta è un difetto, e il cambio è di solo testo — costo: la TUI
   cambia due stringhe in un pezzo che dichiara la TUI invariata.
10. Ruling: righe degli errori di tasti e file in `error.rows`; `NoSpace` 507
    `insufficient_storage`; `RenderBusy` 503 `unavailable` con `Retry-After: 5`, in tutta la v1
    — oggi la v1 perde il dettaglio e chiama «Errore interno» uno spazio pieno o un render
    occupato — costo: `rows` ha tre forme, e un codice nuovo (aggiunta compatibile).
11. Ruling: `GET /api/v1/platform/firmware/{id}` nuova — completa una risorsa che ha `PATCH` e
    `DELETE` (eccezione del §3 di 7a per le risorse migrate) — costo: una rotta.
12. Ruling: totale e quota della libreria in `GET /api/v1/platform/firmware-storage`; predefiniti
    come collezione di `{vendor, model, version}` — un elenco a pagine non porta totali, e una
    mappa con chiavi composte non si pagina — costo: una rotta e una forma diversa da oggi.
13. Ruling: il controllo preventivo del caricamento resta anche nella v1 — un programma che manda
    centinaia di MiB lo vuole quanto la pagina — costo: una rotta.
14. Ruling: nelle impostazioni del provisioning, della directory e della piattaforma il campo
    assente del `PATCH` resta (oggi alcuni sono obbligatori e altri tornano ai predefiniti) —
    convenzione della v1 — costo: le sezioni convertite mandano esplicitamente i campi che oggi
    prendevano il predefinito.
15. Ruling: un MAC non valido nel percorso è 404, non 422 — per un percorso un MAC illeggibile e
    uno che non c'è sono la stessa cosa, come un interno inesistente — costo: un client non
    distingue l'errore di battitura dal telefono assente.
16. Ruling: tipi v1 propri solo per `PhoneView`, `FirmwareEntryView`, `FirmwareDefaultView` e
    `TftpSettingsView`; gli altri tipi del servizio entrano come sono, verificati dal Task 1 —
    sono già senza `_id`, con date RFC 3339 e con i segreti mascherati — costo: un ritocco della
    pagina che cambia quei tipi cambia anche la v1 (la review di 7a lo ha già messo nel backlog
    per gli altri tipi di servizio).
17. Ruling: f4i con `[f4i]=16c`, provisioning di piattaforma e TFTP rifatti e riportati dalla
    sezione (come la 16v); la 16s convertita ma provata solo se la macchina gira sul kernel dei
    moduli installati, con le stesse rotte provate dalla f4i — la 16s non gira oggi per un
    difetto dell'ambiente — costo: la conversione della 16s può restare non provata fino al
    riavvio.
18. Ruling: f4a aggiornata nel pezzo (filtro dei prefissi di 8a) — il confronto esatto della f4a
    diventerebbe rosso al merge — costo: una sezione già verde toccata.
19. Ruling: dopo 8a nessuna `PermissionDeclaration` `/{tenant}/…` resta fuori da pagine del
    pannello e `PanelRoute`, provato da `no_old_tenant_declarations` — la REST del tenant è
    finita — costo: un test d'inventario che 8b allarga alla piattaforma.

## Allegato A — Ricognizione delle rotte vecchie (2026-12-12, HEAD `1260cf1`)

Rotte montate da `app.rs` fuori da `api_v1`, `panel_files`, il router pubblico `/_prov`, login,
logout, `/healthz` e le pagine del pannello. «Sessione della piattaforma» vuol dire
`authenticate_platform_admin` più `require_client_addr` (scritture senza `ClientAddr`: 403); le
rotte della piattaforma non hanno `PermissionDeclaration`. Percorsi del tenant con `{tenant}` =
slug (`mount_with_tenant_prefix`), sessione del tenant (`authenticate_tenant_user`).

### A.1 `crates/yggdrasil-server/src/provisioning/rest.rs`, tenant (8a)

| Metodo | Percorso | Permesso di oggi | Operazione dichiarata | Destino |
|---|---|---|---|---|
| GET | `/{tenant}/phones` | Phones: Elenco | `phones.list` | §8 |
| POST | `/{tenant}/phones` | Phones: Scrittura | `phones.create` | §8 |
| GET | `/{tenant}/phones/models` | Phones: Elenco | `phones.models` | §9 |
| GET | `/{tenant}/phones/{mac}` | Phones: Lettura | `phones.read` | §8 |
| PUT | `/{tenant}/phones/{mac}` | Phones: Scrittura | `phones.update` | §8 |
| DELETE | `/{tenant}/phones/{mac}` | Phones: Scrittura | `phones.delete` | §8 |
| GET | `/{tenant}/phones/{mac}/preview` | Phones: Lettura (file personalizzato solo con Scrittura) | `phones.preview` | §8 |
| GET | `/{tenant}/phones/{mac}/keys` | Phones: Lettura | `phones.keys.read` | §8 |
| PUT | `/{tenant}/phones/{mac}/keys` | Phones: Scrittura | `phones.keys.update` | §8 |
| GET | `/{tenant}/phone-templates` | Phones: Lettura | `phone_templates.list` | §9 |
| GET | `/{tenant}/phone-templates/{vendor}/{model}` | Phones: Lettura | `phone_templates.read` | §9 |
| PUT | `/{tenant}/phone-templates/{vendor}/{model}` | Phones: Scrittura | `phone_templates.update` | §9 |
| DELETE | `/{tenant}/phone-templates/{vendor}/{model}` | Phones: Scrittura | `phone_templates.delete` | §9 |
| GET | `/{tenant}/provisioning` | Phones: Lettura (URL col token solo con Scrittura) | `provisioning.read` | §10 |
| PUT | `/{tenant}/provisioning` | Phones: Scrittura | `provisioning.update` | §10 |
| POST | `/{tenant}/provisioning/token` | Phones: Scrittura | `provisioning.token.rotate` | §10 |
| GET | `/{tenant}/provisioning/directory` | Phones: Lettura (token negli esempi solo con Scrittura) | `provisioning.directory.read` | §11 |
| PUT | `/{tenant}/provisioning/directory` | Phones: Scrittura | `provisioning.directory.set` | §11 |
| GET | `/{tenant}/provisioning/unknown` | Phones: Lettura | `provisioning.unknown.list` | §12 |
| DELETE | `/{tenant}/provisioning/unknown/{mac}` | Phones: Scrittura | `provisioning.unknown.delete` | §12 |
| GET | `/{tenant}/phone-files` | Phones: Lettura | `phone_files.list` | §13 |
| GET | `/{tenant}/phone-files/{vendor}/{model}` | Phones: Scrittura | `phone_files.read` | §13 |
| PUT | `/{tenant}/phone-files/{vendor}/{model}` | Phones: Scrittura | `phone_files.update` | §13 |
| DELETE | `/{tenant}/phone-files/{vendor}/{model}` | Phones: Scrittura | `phone_files.delete` | §13 |
| POST | `/{tenant}/phone-files/{vendor}/{model}/preview` | Phones: Scrittura | `phone_files.preview` | §13 |
| GET | `/{tenant}/firmware` | Phones: Lettura | `firmware.list` | §14 |
| PUT | `/{tenant}/firmware/{vendor}/{model}` | Phones: Scrittura | `firmware.choice` | §14 |

### A.2 `provisioning/rest.rs` e `tftp/rest.rs`, piattaforma (8a)

| Metodo | Percorso | File | Permesso di oggi | Destino |
|---|---|---|---|---|
| GET | `/platform/provisioning` | `provisioning/rest.rs` | sessione della piattaforma | §15 |
| PUT | `/platform/provisioning` | `provisioning/rest.rs` | sessione della piattaforma | §15 |
| GET | `/platform/firmware` | `provisioning/rest.rs` | sessione della piattaforma | §16 |
| POST | `/platform/firmware` | `provisioning/rest.rs` (senza `DefaultBodyLimit`) | sessione della piattaforma | §16 e rotta del pannello (§17) |
| POST | `/platform/firmware/check` | `provisioning/rest.rs` | sessione della piattaforma | §16 e rotta del pannello (§17) |
| GET | `/platform/firmware/defaults` | `provisioning/rest.rs` | sessione della piattaforma | §16 |
| PUT | `/platform/firmware/defaults/{vendor}/{model}` | `provisioning/rest.rs` | sessione della piattaforma | §16 |
| PUT | `/platform/firmware/{short_id}` | `provisioning/rest.rs` | sessione della piattaforma | §16 |
| DELETE | `/platform/firmware/{short_id}` | `provisioning/rest.rs` | sessione della piattaforma | §16 |
| GET | `/platform/tftp` | `tftp/rest.rs` | sessione della piattaforma | §15 |
| PUT | `/platform/tftp` | `tftp/rest.rs` | sessione della piattaforma | §15 |

### A.3 `security/rest.rs`, `backup/rest.rs`, `sip_tls/rest.rs` (8b)

| Metodo | Percorso | File | Permesso di oggi |
|---|---|---|---|
| GET | `/platform/security/networks` | `security/rest.rs` | sessione della piattaforma |
| POST | `/platform/security/networks` | `security/rest.rs` | sessione della piattaforma |
| DELETE | `/platform/security/networks/{network}` | `security/rest.rs` | sessione della piattaforma |
| GET | `/platform/security/access` | `security/rest.rs` | sessione della piattaforma |
| PUT | `/platform/security/access` | `security/rest.rs` | sessione della piattaforma |
| GET | `/platform/security/bans` | `security/rest.rs` | sessione della piattaforma |
| POST | `/platform/security/bans` | `security/rest.rs` | sessione della piattaforma |
| DELETE | `/platform/security/bans/{id}` | `security/rest.rs` | sessione della piattaforma |
| GET | `/platform/security/events` | `security/rest.rs` | sessione della piattaforma |
| GET | `/platform/security/settings` | `security/rest.rs` | sessione della piattaforma |
| PUT | `/platform/security/settings` | `security/rest.rs` | sessione della piattaforma |
| GET | `/platform/security/check` | `security/rest.rs` | sessione della piattaforma |
| GET | `/platform/backup` | `backup/rest.rs` | sessione della piattaforma |
| PUT | `/platform/backup/impostazioni` | `backup/rest.rs` | sessione della piattaforma |
| POST | `/platform/backup/esegui` | `backup/rest.rs` | sessione della piattaforma |
| GET | `/platform/backup/file/{nome}` | `backup/rest.rs` (anche senza `ClientAddr`) | sessione della piattaforma; resta rotta del pannello |
| DELETE | `/platform/backup/file/{nome}` | `backup/rest.rs` | sessione della piattaforma |
| POST | `/platform/backup/file/{nome}/ripristina` | `backup/rest.rs` | sessione della piattaforma |
| GET | `/platform/sip-tls` | `sip_tls/rest.rs` | sessione della piattaforma |
| PUT | `/platform/sip-tls` | `sip_tls/rest.rs` | sessione della piattaforma |
| POST | `/platform/sip-tls/reload` | `sip_tls/rest.rs` | sessione della piattaforma |

### A.4 Cosa resta fuori dalla v1 per scelta

Login e logout del tenant (`POST /{tenant}/login`, `/{tenant}/logout`) e della piattaforma
(`POST /platform/login`, `/platform/logout`), `GET /healthz`, le rotte interne del pannello di
`panel_files.rs` (cinque di import ed export del pezzo 2, sei dei file di 7b, due dei
firmware di 8a, una dei backup di 8b), il router pubblico dei telefoni (`GET|HEAD
/_prov/{token}/…`), le pagine del pannello e le server function `/api/<nome>`.
