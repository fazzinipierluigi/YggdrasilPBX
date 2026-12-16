# Audit del codice: duplicato, obsoleto, ridondante, non ottimizzato

Data: 2026-12-14. Base: `develop` @ `dfc133c`. Stato: **approvato il 2026-12-14** e applicato dal piano `docs/superpowers/plans/2026-12-14-audit-cleanup.md`. Tutti i task sono uniti in `develop` al 2026-12-16 (ultimo merge: `eccbab5`, Task 11). Lo stato di ogni finding è nel §9.

## Metodo

- Workspace di circa 518.000 righe Rust (server 286k, UI 84k, telephony 79k, TUI 50k), più gli script in `packaging/`.
- `cargo clippy --workspace --all-targets` con i lint predefiniti: **nessun warning**. Ripetuto con lint extra (`redundant_clone`, `needless_collect`, `unnecessary_wraps`, `implicit_clone`): risultati in §5.
- Grafo di codebase-memory per codice morto e catene di chiamata. Ogni candidato a grado 0 è stato ricontrollato con grep, perché componenti Leptos, handler axum, default serde e impl di trait risultano a grado 0 a torto.
- Sei revisioni parallele in sola lettura, una per area. I finding principali sono stati ricontrollati a campione sul codice.
- Legenda:
  - **Rischio**: B = basso, M = medio, A = alto.
  - **Conf.**: V = verificato sul codice, P = probabile.
- Gli ID restano quelli delle revisioni per area:
  - S1: layer UI del server;
  - S2: API, servizi ed eventi;
  - S3: chiamate, CDR e runtime;
  - T: telephony e crate minori;
  - U: crate UI;
  - V: TUI, test e packaging.

Sintesi: il codice morto è poco. Non ci sono `TODO`/`FIXME` di progetto e gli `#[allow(dead_code)]` sono legittimi. Il debito vero sta in tre punti:
1. **letture Mongo ripetute** sui percorsi caldi (autenticazione, rigenerazione config, CDR, webhook);
2. **duplicazione a copia-incolla** di helper e scheletri (guardie di permesso, pagine UI, helper di test);
3. **DTO gemelli** fra server, UI e TUI.

---

## 1. Priorità A: alto valore, rischio basso o medio

| ID | Cat. | Problema | Dove | Intervento | Rischio | Conf. |
|---|---|---|---|---|---|---|
| S1-01 | non ottimizzato | `also_allowed` rifà l'autenticazione completa del tenant (circa 7 letture Mongo) a ogni chiamata. Ci sono circa 50 chiamate. Aprire una scheda IVR costa 9 autenticazioni, cioè circa 63 letture. | `ui_manage.rs:397`, `ui_call_apps.rs:207-274,346-355,452`, `ui_routes.rs` (7 chiamate) | `tenant_call`/`user_call` restituiscono anche il `TenantPrincipal`; `also_allowed` diventa un `check_permission` puro, senza I/O. Il modello esiste già: `require_tenant_with_permissions` (`ui_dashboard.rs:113`). | B | V |
| S1-02 | ridondante | Il documento utente si legge due volte a ogni autenticazione del tenant. | `auth.rs:150`, `ui_auth.rs:3288-3293` | `username` dentro `TenantPrincipal`. | B | V |
| T-01 | non ottimizzato | `regenerate_and_reload` (117 chiamanti) rigenera tutto sotto un lock globale: circa 20 letture in serie per tenant, tenant in serie, 5 file riscritti con fsync. Asterisk si ricarica sempre, anche se nulla è cambiato. | `services/mod.rs:70`, `config_gen.rs:3234-3398,4031-4050,4623-4630` | (a) letture concorrenti (`try_join!`, `try_join_all`), rischio B; (b) file scritto e reload solo se il contenuto cambia, escludendo la riga con `now`, rischio M; (c) richieste ravvicinate accorpate in una sola esecuzione, rischio M. | B/M | V |
| T-02 | non ottimizzato | I/O bloccante (`std::fs` + `sync_all`) eseguito nel worker tokio della richiesta HTTP. | `config_gen.rs:426-477`, `config_gen_recording.rs:436` | `spawn_blocking` attorno alla fase di scrittura. | B | V |
| S2-01 | non ottimizzato | `count_pending` è un `count_documents` per ogni evento × ogni webhook, e nessun indice lo copre: oggi gli indici sono `(webhook_id, created_at, _id)` e `(status, next_attempt_at)`. Il dispatcher è seriale, e se resta indietro il bus (4096 eventi) dà `Lagged` e perde eventi. | `webhooks/store.rs:72`, `webhooks/dispatch.rs:82`, `services/webhooks.rs:418,490` | Indice `(webhook_id, status)`; poi una sola aggregazione per evento. | B | V |
| S3-01 | non ottimizzato | Per ogni evento ARI, Varset compresi, `peek` fa `call.clone().finish(false)`: clona circa 15 mappe ed esegue `finish`, che è lungo 245 righe. | `cdr/collector.rs:532-538`, `events/calls.rs:282-299` | Saltare `peek` sugli eventi che non cambiano i segnali, oppure tenere un contatore di versione in `OpenCall`. | M | V |
| S3-03 | dup. + N+1 | I «numeri del tenant» si calcolano in due copie. Ogni chiamata conclusa fa 7 scansioni complete (interni, code, rotte, trunk, slug). | `cdr/writer.rs:214,253-336`, `recordings/mod.rs:223-298` | Una struct `TenantNumbers` condivisa; poi, a parte, una cache con TTL breve. | B (estrazione) / M (cache) | V |
| S3-04 | non ottimizzato | Gli avvisi della segreteria rifanno la scansione completa ogni 60 s e a ogni evento inotify: un `insert_one` per messaggio, anche già avvisato, e il duplicato si scopre solo dall'errore. | `voicemail/notify.rs:122-160,359-368,536-569` | Un `find {$in}` per casella e insert solo dei messaggi mancanti; su inotify si scansiona solo la casella toccata. | B | V |
| S2-04 | duplicato | Il letterale `AppState { … contacts_lookup: Default::default() … }` è scritto a mano **169 volte**: ogni campo nuovo tocca 169 punti. | `nightly.rs:104`, `setup.rs`, `backup/ops.rs`, decine di `tests/it/*.rs` | `AppState::for_tests(mongo)` sotto `cfg(test)` o feature `test-fixtures`. | B | V |
| V-02 | duplicato | Gli helper di test del server sono copiati nello stesso binario `tests/it`: 31 copie di `add_tenant`, 15 di `signed_cookie`, 15 di `platform_cookie`, 8 di `user_with` (46 righe ciascuna), 9 di `login_session_cookie`, 9 di `free_port`, 8 di `tenant_db`. | `crates/yggdrasil-server/tests/it/*` | Un modulo `common/ui.rs`; `free_port` nel testkit. Migrazione meccanica, circa 1500 righe in meno. | B | V |
| S1-05 | duplicato | Esistono 8 varianti di `require_tenant_*`, 4 copie identiche di `user_call` e 4 di `tenant_call`/`tenant_admin` con `Actor`. È il percorso di autorizzazione: va riletto in un punto solo. | `ui_auth.rs:3372-3505`, `ui_cdr.rs:51`, `ui_presence.rs:40`, `ui_phones.rs:633`, `ui_recordings.rs:80`, `ui_applications.rs:68`, `ui_users.rs:78`, `ui_webhooks.rs:63`, `ui_personal_tokens.rs:82` | Un solo `tenant_guard(tenant, Option<perm>) -> (AppState, TenantContext, TenantPrincipal)`. Va fatto insieme a S1-01. | M | V |

## 2. Priorità B: duplicazione strutturale (risparmio in righe e manutenzione)

| ID | Cat. | Problema | Dove | Intervento | Rischio | Conf. |
|---|---|---|---|---|---|---|
| S1-04 | duplicato | Ogni server function del tenant dichiara il permesso 3 volte: voce `UiServerFn`, `PermissionDeclaration` e la chiamata nella funzione. Sono 311 voci, circa 290 `inventory::submit!` e 253 rotte scritte a mano. Nessun test confronta le due tabelle. | `ui_auth.rs:586-3040`, `ui_call_apps`, `ui_voicemail`, `ui_call_services`… | Una macro `ui_server_fn!` che genera la voce e la dichiarazione insieme. Circa 1000 righe in meno. | M | V |
| V-01 | duplicato | Le risposte TUI<->server sono DTO copiati a mano: circa 48 tipi `Deserialize` nella TUI, gemelli di quelli del server, con `match` di conversione 1:1. Il contratto è solo JSON e nessun test decodifica le risposte nei tipi TUI: una deriva passa in silenzio (es. `PhoneItem` ha già perso `last_directory_at`). | `yggdrasil-tui/src/protocol.rs:1069-1871`, `src/ui/*.rs`, `tui_channel/voice.rs:43-117` | Minimo: un test per ogni `Op` che decodifica la risposta reale nel tipo TUI. Pieno: DTO condivisi in un modulo `wire`. | M | V |
| U-01 | duplicato | L'editor a righe ripetibili è copiato in 8 pagine: `rows`, `next`, `add`, `remove` identico, `<For key=id>`, payload JSON. | `follow_me.rs`, `ring_groups.rs`, `secretary_filter.rs`, `ivrs.rs`, `schedule_rules.rs`, `trunk_pricing.rs`, `inbound_rules.rs`, `outbound_rules.rs` | `RowList<T>` generico più un componente `RepeatableRows`. Circa 300-400 righe in meno. | M | V |
| U-02 | duplicato | Dialoghi di conferma, `go(path)` ×8, `ActionError` ×3, `RevokeTokenDialog` ×2 identici. | `applications.rs`, `webhooks.rs`, `personal_tokens.rs`, `users.rs`, `cti.rs`, `contacts.rs`, `roles.rs` | `ConfirmActionDialog` più gli helper in `pages/mod.rs`. Circa 200 righe in meno. | B/M | V |
| S2-02 | duplicato | `services/contacts.rs` e `services/personal_contacts.rs` sono quasi copie: 8 helper identici, `import_csv` e CRUD che differiscono per circa 20 righe. | i due file | Un modulo comune parametrizzato dallo store e dai limiti. Circa 300-400 righe in meno. | M | V |
| S2-03 | duplicato | L'autenticazione Bearer e `touch_last_used` sono copiate fra token delle applicazioni e token personali. Le validazioni dell'etichetta divergono: vuota è un errore in personal, `None` in applications. | `services/applications.rs:865-944`, `services/personal_tokens.rs:877-975` | `authenticate_common<T>` più un `touch_last_used` condiviso. | B | V |
| S3-05 | duplicato | `calls/` e `call_services/` hanno lo stesso scheletro: registro delle sessioni, riconciliazione con backoff, abort, hangup in task, avvio. | `calls/mod.rs:266-604`, `call_services/mod.rs:537-870` | `SessionRegistry<E>` più `retry_with_backoff`. Circa 150 righe in meno. | B | V |
| S3-02 | duplicato | Il nome dei context `tenant-{slug}-…` si genera in un posto e si decodifica in 5. Due decodificatori non gestiscono il nome accorciato con hash. | `cdr/collector.rs:2997-3133`, `cdr/writer.rs:466`, `calls/reconcile.rs:116`; generatore in `config_gen.rs:158,170,3557` | Codifica e decodifica in telephony, con test di andata e ritorno. | M | V |
| T-04 | duplicato | 13 coppie `grant_*`/`revoke_*` con corpo identico nel seed ACL. | `yggdrasil-acl/src/seed.rs:140-730` | `grant_modules`/`revoke_modules` generiche; le funzioni dei passi diventano di una riga. Circa 450 righe in meno. | B | V |
| T-06 | duplicato | Il controllo dell'occupante di una postazione è ripetuto 5 volte nel dialplan. Le chiavi AstDB sono scritte a mano sia in telephony sia nel server. | `config_gen.rs:2754,2873`, `config_gen_dnd.rs:179,238`, `config_gen_apps.rs:1341`; server: `presence.rs:260`, `hotdesk.rs:110`, `runner.rs:249`… | Un helper `desk_check_steps` e costruttori pubblici delle chiavi (`astdb::family_at`…). | B | V |
| T-03 | duplicato | L'escape XML dei vendor (filtro dei caratteri di controllo + `xml_escape`) ha 7 copie, ognuna con una doppia allocazione. | `provisioning/{snom:31,poly:23,gigaset:161,fanvil:21,grandstream:93,custom:172}`, `directory/formats/mod.rs:68` | Un solo `xml_text()` in una passata. | B | V |
| S1-09 | duplicato | Circa 200 bracci `match` enum↔stringa scritti a mano, che ripetono serde. `vendor_name` e `transport_name` sono doppi; `ui_firmware` serializza in JSON solo per ottenere un nome. | `ui_phones.rs`, `ui_call_apps.rs`, `ui_security.rs`, `ui_firmware.rs:38`, `ui_trunks.rs:89` | `as_str()`/`FromStr` in telephony, allineati a serde. Circa 250 righe in meno. | B | V (5 enum) / P |
| V-05 | duplicato | Test della TUI: `press` ×15, `env`, `screen`, `open`, `json`… copiati in 15 file. | `yggdrasil-tui/tests/it/*` | `tests/it/common.rs`. Circa 400 righe in meno. | B | V |
| V-03 | duplicato | In `in-container-test.sh` (25.939 righe) gli helper sono rifatti per sezione: `f4*_get` ×13, `f4*_login` ×11, `f4*_v1` ×9. | `packaging/test/in-container-test.sh` | Helper parametrizzati dal prefisso. Serve un giro di install-test per verificare. | B/M | V |

## 3. Priorità C: ottimizzazioni minori e pulizie locali

**Server (S1, S2, S3)**
- **S1-03**: `platform_ip_trunks` fa O(P×T) letture, perché `ensure_host_available` rilegge tutti i tenant per ogni trunk in attesa. Proposta: una sola istantanea in memoria. Rischio M, perché la logica di sicurezza sull'approvazione va coperta da un test di equivalenza.
- **S1-08**: la dashboard del tenant carica collezioni intere solo per contarle, con 5 `await` in serie. Proposta: `count_documents` o proiezione, più `tokio::join!`.
- **S1-07**: il controllo «tenant esistente e attivo» è copiato 3 volte (`ui_auth.rs:3270`, `login.rs:215`, `cti_routes.rs:129`).
- **S1-10**: helper copiati:
  - `unix()` ×7, e `ui_firmware` usa `/1000` invece di `div_euclid`;
  - `non_empty` ×5;
  - `first_rejected` ×2;
  - `fail` ×4;
  - `cursor` ×2 con semantica diversa (uno fa trim, l'altro no).
- **S1-11**: `cdr_filter` è identico in `panel_files.rs:337` e `ui_cdr.rs:245`; la costante `PERSONAL_DATA_LETTURA` è doppia.
- **S1-12**: 4 corpi di logout quasi identici. `ui_tenant_logout` chiama `server_fn_request` due volte.
- **S1-13**: in 3 punti gli errori si riconoscono confrontando il testo del messaggio (`contains("diversa")`…). Meglio varianti dedicate di `ServiceError`.
- **S1-14**: 5 handler di asset identici in `ui.rs:226-244`.
- **S2-05**: la lista dei tenant è reimplementata (`tenant_migrations.rs:29,62`, `personal_contacts.rs:550`) invece di usare `yggdrasil_db::list_tenant_slugs`/`list_active_tenants`.
- **S2-06**: dopo `update`+`regenerate` si fa un `get` in più (paging, ring_groups, ivrs, schedules, classes, sounds). Verificato per paging; per gli altri va verificato che il dominio non normalizzi.
- **S2-07**: helper ripetuti:
  - `invalid()` ×7;
  - paginazione «limit+1» ×6;
  - wrapper `record`/`audit` ×6, più circa 78 chiamate inline;
  - `ListQuery {…}` ×31;
  - `ApiError` not_found ×26 più 21 funzioni `*_not_found`;
  - `rfc3339` ×4, mentre `services/sip_tls.rs:170` usa un formato forse diverso;
  - `hex` con un `format!` per byte ×5.
- **S2-08**: il bus degli eventi clona in profondità `full` e `masked` e serializza JSON tenendo il `Mutex` globale; `ws.rs:217` fa un `format!` per ogni subscriber.
- **S2-09**: `security/check.rs:1354` legge documenti interi degli interni solo per il campo `_id` (manca la proiezione).
- **S2-10**: in `list_webhooks`/`get_webhook` si carica l'intera applicazione, token compresi, solo per verificare che esista.
- **S3-07**: il purge delle registrazioni fa un delete per documento, un `count_documents` per file orfano (fino a 50.000) e `std::fs` in contesto async.
- **S3-09**: l'helper «serializza o SERVICE_UNAVAILABLE» ha 11 copie in `tui_channel/`; `TenantContext {…}` è scritto a mano 6 volte.
- **S3-10**: `RawStep.kind`/`outcome` sono `String`, confrontate con letterali come `"follow_me"` o `"risposto"`. Proposta: enum. Rischio M, perché il formato su Mongo va lasciato identico.
- **S3-11**: alcune strutture crescono senza limite o costano più del necessario, ma l'impatto oggi è trascurabile:
  - `SEEN`/`LOCKS` in `voicemail/spool.rs` crescono senza limite;
  - `allow_open` in webrtc fa un `retain` O(utenti) a ogni apertura;
  - `CallRegistry::find` è una scansione lineare.
- **S3-12**: il MAC si valida a mano 2 volte prima di `Mac::parse`; `lock().unwrap_or_else(PoisonError::into_inner)` compare ×58 con 3 helper locali; `sip_tls` usa 4 `Mutex` dove ne basterebbe uno.
- **Struttura del CDR**: `cdr/collector.rs` è lungo 7617 righe, di cui il 58% sono test inline. Proposta: spostare i test in `collector/tests.rs`, come già fatto per `calls/session`, e i parser dei nomi in `names.rs`.

**Telephony e crate minori (T)**
- **T-05**: 20 copie del ciclo `while let … push` dove basterebbe `try_collect`, già usato 29 volte.
- **T-07**: il calcolo dello scarto del fuso orario è duplicato fra gigaset/poly e fra yealink/grandstream.
- **T-08**: la costruzione di `GeneratedFile` è ripetuta in 6 vendor. Proposta: `GeneratedFile::xml()`/`text()`.
- **T-09**: `group_orders` clona in profondità interi `Trunk`, tariffe e credenziali comprese, e poi cerca i nomi con costo O(n²).
- **T-10**: `push_str(&format!)` ×58 e `exten_block` dentro `format!` annidati. Proposta: `write!` più il lint `clippy::format_push_string`.
- **T-11**: `references::uses` carica 9-10 collezioni in serie e ordina con `sort_by_key(to_string)`.
- **T-12**: in `lifecycle.rs:111-206` ci sono 5 `AriClient` identici, ognuno con il suo pool HTTP. Ne basta uno, clonato.
- **T-17**: i due `fake_asterisk` duplicano il parsing della configurazione. La duplicazione è dichiarata voluta.
- **T-18**: i byte casuali in base64 sono generati in 4 copie; il blocco di conferma «premi 1» è copiato fra ring group e follow-me.

**UI (U)**
- **U-04**: la lettura di `Polled` con il fallback a `last_valid` compare ×12; inoltre ogni poll clona tutto il valore. Proposta: `Polled::current()`.
- **U-05**: la pagina di dettaglio dell'interno chiama `extension_get` due volte al caricamento, e il poll ricarica tutto il dettaglio ogni 5 s.
- **U-06**: `ListGrid` ricarica gli elenchi interi ogni 5 s senza paginazione. La chiave del `<For>` usa `format!("{row:?}")` più un hash per ogni riga a ogni poll. Proposta: hash derivato invece di Debug, e paginazione per i tenant grandi. Rischio M.
- **U-03**: `TextInput` è identico byte per byte in `applications.rs` e `webhooks.rs`.
- **U-09/U-10**: varianti di `Alert` scritte a mano, con classi incoerenti (`/50` contro `/60`, ×35); contenitori `rounded-md border p-3` scritti a mano ×17. Proposta: componenti `WarningAlert`/`DestructiveAlert` e `Card`.
- **U-11**: durate formattate in 4 modi: le chiamate mostrano `1:15:00`, la CTI `75:00`. Proposta: un solo `clock(seconds)`.
- **U-12**: piccoli helper copiati: `tab_of` ×5, `state_badge` ×5, `when` ×4, `status_badge` ×3, `query_from_url`/`page_href` ×2, 15 funzioni `*_notice`.
- **U-14**: 119 `Resource::new(|| (), …)` che potrebbero essere `OnceResource`.
- **U-15**: l'Effect di `MessageRow` costa O(n²) per aggiornamento (`cti.rs:2198`).

**TUI, test e CI (V)**
- **V-09**: con un filtro attivo, il filtro dei log fa `to_lowercase()` su 5000 righe a ogni frame (250 ms) e a ogni tasto (`yggdrasil-tui/src/ui/logs.rs:182`).
- **V-06**: `TestMongo` è identico in 5 crate e `every_test_file_is_compiled` in 11 `main.rs`. La guardia si può spostare nel testkit; `TestMongo` no senza attenzione, perché creerebbe un ciclo con `yggdrasil-db`.
- **V-04**: `in-container-test.sh` contiene 145 `sleep`, circa 240 s per sistema. Proposta: rivedere quelli che seguono un `wait_for` riuscito. Conf. P.
- **V-10**: 79 `sleep` di 150 ms o più nei test Rust (`voicemail_notify` circa 9,5 s, `call_services_conference` 5,6 s). Proposta: `start_paused`/`time::advance` dove i timer sono di tokio. Conf. P.
- **V-08**: la CI non ha cache di cargo, e nextest si scarica da `latest` senza versione fissata.

## 4. Codice e file obsoleti

| ID | Cosa | Dove | Proposta | Conf. |
|---|---|---|---|---|
| T-13 | `poly::master_file`: `pub`, zero riferimenti | `yggdrasil-telephony/src/provisioning/poly.rs:35` | rimuovere | V |
| S3-08 | `calls::wait_reply` è usato solo dai test, con semantica diversa da `reply_within` | `calls/mod.rs:214` | rimuovere; i test usano `reply_within` | V |
| U-08 | 15 costanti e un componente senza riferimenti: `COPY_KEY`, `COLUMN_VERSION`, `COLUMN_VOICEMAIL`, `NUMBERS`, `NOTES_HIDDEN_NOTE`, `usage_text`, `URL_COPIED`, `MODEL_LINES_LABEL`, `MODEL_KEYS_LABEL`, `MAX_SOURCE_BYTES`, `SHA_COPIED`, `RETENTION_DEFAULT_DAYS`, `SAVE_NETWORKS`, `PlainField`, `MOBILE_DELAY_HINT` (il suo commento non è più vero) | `yggdrasil-ui/src/{backup,contacts,personal_contacts,phones,recordings,webhooks}.rs`, `pages/phone_keys.rs:940`, `pages/extensions.rs:1254` | rimuovere, dopo aver controllato i test `texts_match_spec` | V |
| U-07 | parti del registro rust-ui mai usate: `use_theme_mode.rs` (108 righe), la parte virtualizzata, modificabile e fissabile di `data_grid.rs` (circa 600 righe), `use_virtual_scroll.rs`, `use_cell_edit.rs` | `yggdrasil-ui/src/components/` | rimuovere, **se** il registro non si tratta come vendor intoccabile (vedi §6) | V |
| V-07 | 8 spike SIPp non usati da script o CI: `spike-recordings`, `-voicemail`, `-services`, `-security`, `-tls`, `-tftp-pnp`, `-contacts`, `-webrtc`. Restano utili `spike-stasis-calls`, `-call-commands` e `-presence-dnd`, che generano fixture. | `packaging/test/sipp/` | rimuovere (la storia resta in git) o archiviare; unificare i 3 Dockerfile identici | V |
| V-03b | funzioni shell mai chiamate: `vk_count`, `tr_closed_section`, `f4c_code` | `in-container-test.sh:4941,10091,15312` | rimuovere | V |
| V-11 | `docs/progress/plans/` contiene solo `.gitkeep`; 12 commenti di testa parlano di «MongoDB con testcontainers», superati dal pool del testkit; `adopt-loose-tests.py` non è referenziato da nulla | vari | correggere i commenti; lo script resta finché esistono branch vecchi | V / P |
| S1-12b | le rotte form `POST /{t}/login|logout` e `/platform/login|logout` sono usate solo dai test; la UI usa le server function | `app.rs:16-29`, `login.rs`, `platform_auth.rs` | rimuovere solo se non sono API pubblica (vedi §6) | V |

## 5. Dipendenze e risultati di clippy

- **Dipendenze non usate** (cargo e verifica manuale):
  - `[workspace.dependencies]`: `yggdrasil-tools`, `-heimdall`, `-bifrost`, `-sandbox`, `-vault` non le usa nessun crate;
  - `muspell` dipende da `yggdrasil-shared` senza usarlo;
  - `yggdrasil-ui`: `leptos_axum` (optional) non è usata;
  - `yggdrasil-acl`: `http = "1.5.0"` non è mai importata.
- **Versioni non centralizzate**:
  - `asterisk-supervisor/Cargo.toml:11-12` usa `path = "../…"`;
  - `tokio` è scritta in chiaro nelle dev-dependencies di acl, auth, db e telephony;
  - `tower` compare ×3;
  - `rustix` è scritta in chiaro in `server/Cargo.toml:56`.
- **Cargo.lock**: 45 crate in più versioni, ma i duplicati vengono da dipendenze esterne (`cookie`, `axum`, `mongodb`, `leptos`). Nessun intervento utile.
- **Lint extra di clippy**:
  - 181 `redundant_clone`, di cui 140 in `yggdrasil-ui/src/pages` (extensions 18, phones 13, contacts 10, webhooks 9…). Quasi tutti si correggono con `cargo clippy --fix`.
  - 11 `needless_collect` (es. `cdr/collector.rs:507`, `services/phones.rs:381`, `config_gen_security.rs:136,280`).
  - 10 `unnecessary_wraps` (es. `calls/session.rs:2163`, `ui_routes.rs:101`, `ui_voicemail.rs:498`, `provisioning/catalog.rs:416,562`).
  - 1 `implicit_clone` (`ui_phones.rs:1420`).

## 6. Decisioni che spettano a te

1. **Crate segnaposto** (T-16). `bifrost`, `heimdall`, `sandbox` e `vault` sono previsti vuoti dalla roadmap fino alle Fasi 5-6. `yggdrasil-shared` invece non compare in nessuna fase. Proposta: rimuovere `yggdrasil-shared` e la dipendenza di `muspell` da esso; per gli altri quattro togliere solo le voci inutili da `[workspace.dependencies]`, oppure lasciarli come sono.

   *Decisione: nessun intervento. Crate, voci di `[workspace.dependencies]` e dipendenza di `muspell` da `yggdrasil-shared` restano come sono.*
2. **Registro rust-ui come vendor** (U-07). Se `components/ui` va trattato come codice importato, si lascia stare: un `ui add` futuro reintrodurrebbe le parti rimosse.

   *Decisione: in attesa di risposta. Applicata la raccomandazione del piano: rimosso solo `use_theme_mode.rs`, il resto del registro resta (Task 9).*
3. **Doppia autenticazione sulle server function di piattaforma** (S1-06). Oggi la guardia e `require_platform` autenticano due volte, per difesa in profondità dichiarata (`ui_auth.rs:73`). Si può tenere, oppure far leggere a `require_platform` il `PlatformAdminId` già verificato.

   *Decisione: ridurre. `require_platform` riusa il `PlatformAdminId` messo dalla guardia (Task 1).*
4. **Rotte form di login e logout** (S1-12b): sono API pubblica o si possono rimuovere?

   *Decisione: rimuovere. Le rotte form sono usate solo da test e install-test, l'API usa token Bearer (Task 6).*
5. **Due Collector sullo stesso flusso di eventi** (S3-06). La separazione è voluta, perché un panico negli eventi live non deve toccare il CDR, ma raddoppia il lavoro. Proposta: lasciare com'è e passare a `Arc<CallEvent>` solo per eliminare il clone ×4 (`events/pipeline.rs:49`).

   *Decisione: i due Collector restano. Gli eventi passano come `Arc<CallEvent>` (Task 2 e Task 4).*
6. **Etichetta vuota dei token**: è un errore per i token personali e diventa `None` per le applicazioni (S2-03). La divergenza è voluta?

   *Decisione: la divergenza non è voluta. Vale una regola sola, quella dei token personali: etichetta vuota, 422 `validation` (Task 7).*
7. **DTO della TUI** (V-01): un test di contratto (minimo) oppure tipi condivisi (pieno)?

   *Decisione: tipi condivisi, nel crate nuovo `yggdrasil-wire` e non in `yggdrasil-shared` (Task 11).*
8. **DTO della UI rispetto al server** (U-13): sono 298 struct speculari, separate per scelta, perché il WASM non deve dipendere dal server. Proposta: nessun intervento, salvo allineare `parse_mac` (la UI fa `trim`, il server no).

   *Decisione: unire dove possibile, nello stesso crate `yggdrasil-wire` (Task 11).*

## 7. Verificati e senza problemi

- Migrazioni dei tenant: sono versionate e ad ogni avvio ripetono solo letture. Nessuna migrazione obsoleta viene rieseguita.
- `#[allow(dead_code)]`: solo `api_v1/phones.rs:258,270` (schema OpenAPI) e `testkit/src/lib.rs:50,52` (guardie RAII). Entrambi legittimi.
- Lock tokio tenuti attraverso `await` (presence, hotdesk, sip_tls, sale conferenza): sono serializzazioni volute e commentate.
- L'estrattore `V1Tenant` dell'API REST autentica una sola volta per richiesta.
- Il profilo WASM è già ottimizzato (opt-level z, LTO, panic=abort) e le dipendenze della UI sono leggere.
- I piani in `docs/superpowers/plans` sono tutti chiusi.

## 8. Proposta di lotti di lavoro

Ogni lotto è un branch con i test filtrati via `packaging/dev/test.sh`. I lotti sono in ordine di valore/rischio.

1. **Autenticazione UI senza N+1**: S1-01, S1-02, S1-05, S1-07, S1-10.
2. **Percorsi caldi Mongo**:
   - S2-01: indice e conteggio dei webhook;
   - S3-03: estrazione di `TenantNumbers`;
   - S3-04: avvisi della segreteria;
   - S3-07: purge delle registrazioni;
   - S1-08: dashboard;
   - S2-09, S2-10.
3. **Rigenerazione della configurazione**: T-01(a), T-02, T-12; poi T-01(b) e (c) in un passo separato.
4. **CDR**: S3-01 (`peek`), S3-02 (codifica dei context), spostamento dei test di `collector.rs`.
5. **Fixture e helper di test**: S2-04 (`AppState::for_tests`), V-02, V-05, V-06 (guardia).
6. **Pulizia obsoleti e dipendenze**: tutta la §4 approvata, la §5 e `cargo clippy --fix` per i clone ridondanti.
7. **Duplicazione strutturale del server**: S2-02, S2-03, S3-05, S3-09, S2-05, S2-07, S1-09, S1-11…S1-14.
8. **Duplicazione in telephony**: T-03, T-04, T-05, T-06, T-07, T-08, T-09, T-10, T-11.
9. **UI**: U-01, U-02, U-03, U-04, U-05, U-06, U-09/U-10, U-11, U-12.
10. **Inventario dei permessi**: S1-04 (macro). Rischio medio, va fatto da solo.
11. **Contratto della TUI**: V-01, secondo la decisione 7 della §6.
12. **Script e CI**: V-03, V-04, V-07, V-08, V-10.

## 9. Stato dei finding dopo la revisione

Stati: fatto, parziale, saltato, rimandato, non richiesto, da verificare. «Task» è il task del piano che ha chiuso il finding.

| ID | Stato | Task | Note |
|---|---|---|---|
| S1-01 | fatto | 1 | `TenantGuard`: `also_allowed` è un controllo puro, test `ivr_get_authenticates_once`. |
| S1-02 | fatto | 1 | `username` in `TenantPrincipal`, una sola lettura dell'utente. |
| S1-03 | fatto | 2 | Istantanea dei trunk e `host_holders` pura, con test di equivalenza. |
| S1-04 | fatto | 10 | Macro `ui_server_fns!` sull'intera tabella; −740 righe, 534 dichiarazioni identiche. |
| S1-05 | fatto | 1 | `tenant_guard` unico al posto delle varianti `require_tenant_*`; restano `require_web_cti` e `require_tenant_self_session`. |
| S1-07 | fatto | 1 | `tenant::active_tenant` unica. |
| S1-08 | parziale | 2 | Conteggi e `join!` fatti; gli interni restano letti per intero (un test attende l'errore di deserializzazione). |
| S1-09 | fatto | 7 | Macro `wire_names!` su 16 enum, `as_str`/`FromStr` con test `as_str_matches_serde`. |
| S1-10 | fatto | 1 | Helper unici in `ui_manage`; i due `cursor` restano separati per semantica diversa. |
| S1-11 | fatto | 7 | `cdr_filter` e costante unici. |
| S1-12 | fatto | 1, 7 | `login::end_session` comune; `platform_request` estrae stato e cookie una volta. |
| S1-13 | fatto | 7 | Varianti `PasswordUnchanged`, `TokenLimit`, `ExternalClassRequired`; il riconoscimento di `Cycle` resta sul testo. |
| S1-14 | fatto | 7 | Un solo `embedded_asset(prefix)`. |
| S1-12b | fatto | 6 | Rotte form rimosse (decisione 4); test e install-test passano alle server function. |
| S2-01 | fatto | 2 | Indice `(webhook_id, status)` nella migrazione 5 e `count_pending_many`; sui DB già migrati l'indice manca. |
| S2-02 | fatto | 7 | `trait ContactScope` con due impl; CRUD e `import_csv` generici. |
| S2-03 | fatto | 7 | `authenticate_bearer`, `touch_last_used`, `validate_label`; etichetta vuota ora 422 anche per le applicazioni. |
| S2-04 | fatto | 5 | `AppState::for_tests` in 169 punti; restano 2 letterali di produzione in `main.rs`. |
| S2-05 | fatto | 7 | `list_tenant_slugs`/`list_active_tenants` in `tenant_migrations` e `personal_contacts`. |
| S2-06 | parziale | 7 | Fatto per paging, ring group, IVR, orari e classi; sounds escluso, il dominio scrive `updated_at`. |
| S2-07 | fatto | 7 | Helper unificati; restano alcuni `ServiceError::Invalid` letterali e 13 match `ApiError` con rami in più. |
| S2-08 | fatto | 7 | `Envelope` con `Utf8Bytes`, serializzazione fuori dal lock, frame identici byte per byte. |
| S2-09 | fatto | 2 | Proiezione `{_id: 1}` in `security/check.rs`. |
| S2-10 | fatto | 2 | `application_grants` al posto di `get_application`, senza leggere i token. |
| S3-01 | fatto | 4 | `version` in `OpenCall` e salto di `peek`; test `peek_skipped_signals_equal` su 79 fixture. |
| S3-02 | parziale | 4 | `context_names` unico per i context a nome accorciato; il context dei trunk in `OpenCall::attach` resta (vedi sotto). |
| S3-03 | fatto | 2 | `TenantNumbers` condiviso; cache con TTL non fatta, per scelta del piano. |
| S3-04 | fatto | 2 | `find {$in}` per casella, scansione mirata su inotify. |
| S3-05 | parziale | 7 | Unificati registro delle sessioni e backoff; lo scheletro abort/hangup/start diverge troppo. |
| S3-07 | fatto | 2 | Purge a lotti da 500, file rimossi in `spawn_blocking`. |
| S3-08 | fatto | 6 | `wait_reply` rimosso, i test usano `reply_within`. |
| S3-09 | fatto | 7 | `tui_channel::json` e `TenantContext::new`; le destrutturazioni restano. |
| S3-10 | fatto | 4 | `StepKind`/`StepOutcome`, documenti Mongo invariati. |
| S3-11 | fatto | 7 | `SEEN`/`LOCKS` limitati a 4096 (`SEEN` si svuota, non è un LRU); `allow_open` pota la voce dell'utente. |
| S3-12 | fatto | 7 | `lock_unpoisoned` per i Mutex (gli RwLock no), MAC con `Mac::parse`, un solo `Mutex` in `sip_tls`. |
| CDR struttura | fatto | 4 | Test in `collector/tests.rs`, parser in `names.rs`, marcatori in `markers.rs`. |
| T-01 | fatto | 3 | (a) letture concorrenti, (b) scrittura e reload solo se cambia, (c) single-flight. Il reload condizionato ha richiesto `last_regeneration` in `/status` per l'E2E. |
| T-02 | fatto | 3 | Fase di scrittura in un solo `spawn_blocking`. |
| T-03 | fatto | 8 | `xml_text` unico in `provisioning/xml.rs`. |
| T-04 | fatto | 8 | `grant_modules`/`revoke_modules`; test `seed_versions_unchanged` scritto prima. |
| T-05 | fatto | 8 | `collect_sorted` e `try_collect`; restano i cicli che non sono un `push` semplice. |
| T-06 | fatto | 8 | `desk_check_steps` e modulo `astdb`; restano letterali i context statici del dialplan. |
| T-07 | fatto | 8 | `provisioning/tz.rs`. |
| T-08 | fatto | 8 | `GeneratedFile::xml`/`text`; le rubriche tengono `file()` per il content-type. |
| T-09 | fatto | 8 | `order_by_cost` restituisce indici, senza clone dei trunk. |
| T-10 | fatto | 8 | `write!` e `exten_block_into`, lint `format_push_string` attivo nel crate. |
| T-11 | fatto | 8 | `collect_uses` con `try_join!`; le rotte in entrata non si leggono più per `destination_users`. |
| T-12 | fatto | 3 | Un solo `AriClient` e un solo URL degli eventi. |
| T-13 | fatto | 6 | `poly::master_file` rimosso. |
| T-17 | fatto | 8 | Parsing dei due `fake_asterisk` condiviso con `#[path]`, nonostante il report lo desse per voluto. |
| T-18 | fatto | 8 | `random_token`, `random_bytes` e `hex` in `yggdrasil-tools`; segreto dei webhook resta base64 STANDARD. |
| U-01 | fatto | 9 | `RowList` e `RepeatableRows` in 8 pagine. |
| U-02 | fatto | 9 | `ConfirmActionDialog`, `go` e `ActionError` comuni. |
| U-03 | fatto | 9 | `TextInput` unico (la variante di `destination` tenuta, HTML diverso). |
| U-04 | parziale | 9 | `Polled::current` in extensions e trunks; restano letture fresh-or-`last_valid` in 6 pagine. |
| U-05 | fatto | 9 | Server function `extension_status` per il poll, una sola chiamata al caricamento. |
| U-06 | fatto | 9 | Chiave da `Hash` invece di `Debug`; la paginazione lato server è fuori dal piano. |
| U-07 | parziale | 9 | Rimosso solo `use_theme_mode.rs`; decisione 2 mai chiarita, `data_grid` e gli hook restano. |
| U-08 | fatto | 6 | Le 15 voci rimosse dopo grep di nomi e valori. |
| U-09 | fatto | 9 | `WarningAlert`/`DestructiveAlert` sulla variante `/60`; i Badge `/50` restano. |
| U-10 | parziale | 9 | 9 contenitori su 17 convertiti a `Card`; gli altri 8 sono `pre`, `li`, `fieldset` o righe trascinabili. |
| U-11 | fatto | 9 | `utils::clock`: `h:mm:ss` oltre l'ora, eccezione dichiarata. |
| U-12 | fatto | 9 | Helper unificati; i badge con classi diverse e `platform_notice`/`backup_notice` dinamici restano. |
| U-13 | fatto | 11 | 21 gemelli e 1 involucro uniti in `yggdrasil-wire`; `CtiDevicesView` e altri 5 vicini non uniti. |
| U-14 | fatto | 9 | 120 `Resource::new` su 38 file convertiti in `OnceResource`; escluso `layout.rs`. |
| U-15 | fatto | 9 | `Memo<HashMap>` condiviso per `MessageRow`. |
| V-01 | fatto | 11 | Tipi condivisi in `yggdrasil-wire` e test di contratto su ogni `Op` (128 decodificate, 118 senza payload, 5 non eseguibili). |
| V-02 | fatto | 5 | `common/ui.rs` e `free_port` nel testkit; restano le varianti con firma o semantica diversa. |
| V-03 | fatto | 12 | `v_get`, `v_login`, `v_v1`, `v_call`, `v_dial`; restano `f4j_get` e `f4h_call` (sequenze diverse). |
| V-03b | fatto | 6 | `vk_count`, `tr_closed_section`, `f4c_code` rimosse. |
| V-04 | saltato | 12 | Nessun `sleep` rimosso: tutti gli 86 sono attese negative o assestamenti di Asterisk; i ~240 s non si recuperano. |
| V-05 | fatto | 5 | `tests/it/common.rs` della TUI usato da 16 file; `render.rs` tiene `press` proprio. |
| V-06 | parziale | 5 | Guardia spostata nel testkit; `TestMongo` resta duplicato per il ciclo con `yggdrasil-db`. |
| V-07 | fatto | 6 | 8 spike rimossi; un solo `Dockerfile.spike` per i tre rimasti (non rilanciati, solo `bash -n`). |
| V-08 | fatto | 12 | Cache di cargo con action fissata per SHA, nextest `0.9.151` in `versions.env`. |
| V-09 | fatto | 13 | Mancava nel piano; ogni riga tiene la forma minuscola calcolata all'arrivo (commit `6e21e5f`). |
| V-10 | parziale | 5 | Solo `call_services_conference` (`pause`/`advance`); `voicemail_notify` attende I/O reale. |
| V-11 | fatto | 5 | 12 commenti corretti; `adopt-loose-tests.py` e `.gitkeep` restano come previsto. |
| §5 dipendenze | parziale | 6 | Tolte `http` (acl) e `leptos_axum` (ui); crate segnaposto, voci workspace e `muspell` restano (decisione 1). |
| §5 versioni | fatto | 6 | `asterisk-supervisor`, `tokio` dev, `tower` e `rustix` con `workspace = true`. |
| §5 Cargo.lock | non richiesto | — | Duplicati da dipendenze esterne, nessun intervento utile. |
| §5 clippy | parziale | 6, 13 | `redundant_clone` 181→3 voluti, `implicit_clone` 1→0, `unnecessary_wraps` 5 del report corretti, `needless_collect` lasciati (necessari). Rilancio finale: Task 13, passo 2. |

### Esito della revisione finale

Revisione dell'intero lavoro (`78e703f..f9fab66`): pronto con correzioni, poi tutte confermate da una seconda revisione.

**Corretti nel Task 13**
- `events/bus.rs`: `envelope_tail` non va più in panic con una stringa vuota (`29a2670`).
- `-cnam` nei nomi dei context: un tenant con slug che finisce in `-cnam` perdeva l'interno di origine nei CDR. Regressione del Task 4, corretta in `24237bd`.
- Indice TTL dei CDR: i test con date fisse inserivano record che MongoDB cancellava a metà test. Corretti `api_v1_cdr`, `ui_cdr`, `resource_pages`, `tui_channel`, `tui_contract` (`c10f515`, `7ed9b3c`).
- Test instabile in `in-container-test.sh:9750` (verso 185, una volta su debian-12): annotato nel JOURNAL (`f9fab66`).
- Link di documentazione superati e blocchi `OnceResource` ridondanti (`7c01809`, `9591716`).
- 207 `redundant_clone` reintrodotti nelle pagine della UI dal Task 9 (`b52a5a0`).

**Restano, valutati non bloccanti**
- `tenant_migrations.rs:28,54`: un `_id` non stringa fa fallire tutto `list_tenant_slugs`. Oggi non può accadere.
- `yggdrasil-telephony` e `yggdrasil-auth` dipendono da `yggdrasil-tools` solo per `random_token` e `hex`. Possibile spostamento in un crate foglia.
- Nomi di trunk oltre 35 caratteri: il CDR salva l'hash del context come soggetto. Difetto preesistente, da decidere (vedi S3-02).
- Copie campo per campo ormai morte in `tui_channel` (`link.rs:47`, `contacts.rs:238`, `sip_tls.rs:65`).
- `CtiDevicesView` non unito per conflitto di nome con `ExtensionDevices`. Scelta per l'utente.
- Enum gemelli fra UI e server non valutati. Possibile lavoro futuro.
- Prova di idratazione nel browser: fatta il 2026-12-16 sulla demo con la release di develop (188 schermate, console letta, più la CTI). Nessuna regressione della revisione. Trovato un difetto preesistente (presente anche nel binario del 13/12): blocchi dentro `AlertDescription`, che è un `<p>`, mandavano in panic l'idratazione di backup e provisioning della piattaforma; corretto in a03bc7e con il test di guardia `alert_description_inline`.
