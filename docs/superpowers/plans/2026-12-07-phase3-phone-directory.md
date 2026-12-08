# Directory per i telefoni (Fase 3, pezzo 8) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** rubrica servita ai telefoni dal server di provisioning con lo stesso token e lo stesso MAC della configurazione, nei formati Yealink, Snom (tbook e minibrowser), Grandstream, Fanvil, Poly e JSON generico; tre elenchi (interni, rubrica condivisa, contatti personali dell'utente legato alla linea 1, solo con il suo consenso, solo in HTTPS, mai sulle postazioni); ricerca remota, limite di voci, paginazione, `ETag`; URL della directory nei file generati, tasto «Rubrica» e variabili `directory` nei template; ultimo scaricamento registrato sul telefono; impostazioni «Rubrica sui telefoni» da REST, pannello e TUI; migrazione del tenant 20; prova end-to-end 16v; chiusura della Fase 3. Seed delle ACL invariato (8), nessun controllo nuovo in `check-security`.

**Architecture:**
- **Dominio** in `crates/yggdrasil-telephony/src/provisioning/directory/` (modulo nuovo): `mod.rs` (tipi `DirectoryFormat`, `DirectoryList`, `DirectoryEntry`, `DialNumber`, `DirectoryLinks`, `DirectorySettings`, `LastDirectory`, `LastPersonal`, costanti), `content.rs` (`dial_form`, ricerca degli interni, assemblaggio e taglio, funzioni pure), `store.rs` (impostazioni, `record_directory`, `record_personal`, letture degli interni; rubrica e personali **solo** con `ContactStore::shared` e `ContactStore::personal`), `formats/` (`yealink.rs`, `snom.rs`, `grandstream.rs`, `fanvil.rs`, `poly.rs`, `json.rs`, funzioni pure). In più: `catalog.rs` (`RequestedFile::Directory`, `<mac>-directory.xml`), `model.rs` (`PhoneProfile.directory`, `Phone.last_directory`, `Phone.last_personal`), `keys.rs` (`KeyKind::Directory`, `KeyAction::Directory`), i sei generatori (chiavi della directory solo con `directory: Some`), `mod.rs` (`masked_profile`), `custom.rs` (variabili), `migrations.rs` (20), `contacts/personal.rs` del pezzo 7 (`PersonalSettings.phone_directory`).
- **Server** in `crates/yggdrasil-server/src/provisioning/`: `fetch.rs` (ramo `Directory` di `decide`, dal pezzo 5), `directory.rs` nuovo (rotta `dir/`, costruzione, `ETag`/304, semaforo e secchiello per telefono), `http.rs` (traduzione della risposta e `masked_path`), `profile.rs` (`DirectoryLinks` in `build_profile`), `rest.rs` (`/provisioning/directory`, dettaglio del telefono), `mod.rs` (`ProvisioningShared`: semaforo e secchiello); `personal/rest.rs` e `services/personal_contacts.rs` del pezzo 7 (`phone_directory`, `phone_directory_last`); `services/audit.rs`; `tftp/` del pezzo 5 (rifiuto della directory); `ui_phones.rs`, `ui_personal_contacts.rs`, `tui_channel/`.
- **UI e TUI**: testi in `crates/yggdrasil-ui/src/phones.rs` (rubrica sui telefoni, tasto) e nel modulo dei testi personali del pezzo 7; card nella pagina «Provisioning», riquadro nella pagina del telefono, tipo nei tasti, Switch in «I miei contatti»; TUI: form nella schermata «Provisioning», dettaglio del telefono, tipo nei tasti.

**Tech Stack:** Rust (Axum 0.8, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `insta`, `sha2` (già nel workspace), `minijinja` del pezzo 3; `xmllint` o `python3` nei container della prova. Nessuna dipendenza nuova.

**Spec:** `docs/superpowers/specs/2026-12-07-phase3-phone-directory-design.md` (autorità). Se l'esecutore la sposta, aggiorna questo riferimento nello stesso commit. Dipende da spec e piani dei pezzi 4-7: `2026-12-05-phase3-sip-tls-design.md`, `2026-12-07-phase3-tftp-pnp-design.md` (con `decide` in `fetch.rs`), `2026-12-07-phase3-contacts-design.md` e `docs/progress/tasks/2026-12-07-prova-rubrica.md`, `2026-12-07-phase3-personal-contacts-design.md`.

## Global Constraints

- **Git**
  - Branch `feat/phase3-phone-directory` da `develop` (`794d0bf`); spec e piano sono i primi commit. Il Task 1 (ricerca sulla documentazione) può partire subito. **Prima del Task 2** il branch si riallinea su `develop` con i pezzi 4, 5, 6 e 7 uniti: le migrazioni del tenant 16-19, il seed 8, `Channel` e `decide` in `provisioning/fetch.rs`, `needs_secure_channel()`, `ContactStore::{shared, personal}` con `directory(limit, q)`, `personal::linked_user`, `personal_settings`, `SelfRoute`, la pagina «I miei contatti» e le sezioni 16r-16u devono esserci, altrimenti il Task 2 non parte (la 20 deve seguire la 19).
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON come nella spec (`interni`, `rubrica`, `personali`, `tutte`, `interno`, `ufficio`, `cellulare`, `casa`, `fax`, `altro`, `enabled`, `extensions`, `shared`, `personal`, `max_entries`, `refresh_min`, `outside_prefix`, `last_directory`, `last_personal`, `phone_directory`, `phone_directory_last`, `rubrica_tagliata`, `rubrica_mai_scaricata`, `directory`).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!`/`todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings` puliti, in due chiamate separate.
- **Test**
  - Sempre `timeout -s KILL 900` davanti a cargo; un solo comando cargo per chiamata, mai due nello stesso comando.
  - Mai `cargo test` in background. Mai `cargo test` sull'intera workspace o su tutti i test del server: un crate con `-p <crate> --lib` o un file di test con `--test <nome>`, uno alla volta.
  - Ogni comando cargo con `TMPDIR=$PWD/target/tmp`. Ogni suite con MongoDB (testcontainers) sotto lucchetto e con 4 thread, una alla volta, per esempio:
    `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test <nome>`
  - Zero container testcontainers rimasti a fine task (`docker ps --filter label=org.testcontainers=true -q` vuoto). Negli agenti in parallelo nessun test con testcontainers nello stesso momento: chi arriva dopo aspetta il lucchetto.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Worktree con il proprio `target/` (il lucchetto resta nel `target/tmp` del worktree principale, percorso assoluto): mai `CARGO_TARGET_DIR` condiviso fra checkout. Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
  - I test della rotta pubblica e del TFTP si legano solo a `127.0.0.1` con porta 0: due agenti in parallelo non si contendono porte.
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC, `install.sh` e `pjsip.conf` non cambiano. Nessuna porta nuova.
- **Riservatezza (regola del pezzo):**
  - L'elenco «personali» si legge **solo** con `ContactStore::personal(db, owner)` dove `owner` = `personal::linked_user(db, phone.extension)`; nessun `collection("personal_contacts")` nuovo (il test d'origine `no_raw_personal_collection_access` del pezzo 7 resta verde senza allargare l'elenco dei file ammessi).
  - Personali solo con: tenant `personal: true`, linea 1 non postazione, utente legato esistente, `phone_directory: true`, canale HTTPS. Altrimenti elenco vuoto (o 404 se il tenant lo spegne).
  - Mai nomi, numeri, testo cercato (`q`) o token in log, audit, eventi, messaggi d'errore o documenti del telefono. `masked_path` senza query. Test con il log catturato nei Task 3 e 5.
  - `last_personal` mai nella REST o nelle pagine dei telefoni, solo in `GET /{t}/me` del suo `user_id`.
  - Ogni URL della directory in un `PhoneProfile` passa da `masked_profile` (anteprima, `<token>`) e da `mask_url` (`Debug`).
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI nel crate `yggdrasil-ui`; ogni messaggio che arriva al browser in `MANAGE_MESSAGES` (`crates/yggdrasil-ui/src/server/manage.rs`). Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Compatibilità:** con la directory spenta (predefinito) ogni file generato resta identico byte per byte a quello del pezzo 7: **nessuno snapshot `insta` esistente cambia** (i profili dei test esistenti hanno `directory: None`); gli snapshot nuovi sono solo quelli dei formati e del caso «acceso». Le asserzioni esistenti di `provisioning_http`, `provisioning_routing`, `phones_api`, `ui_phones`, `tui_channel`, `personal_api`, `contacts_api` non cambiano. Cambia di proposito **solo** l'insieme atteso del test `public_routes` (una `PublicRoute` nuova), elencato nel commit del Task 2. Documenti dei telefoni senza `last_directory`/`last_personal`, tasti salvati senza `directory` e `personal_settings` senza `phone_directory` si leggono come prima.
- **Valori**

  | Voce | Valore |
  |---|---|
  | rotta | `GET\|HEAD /_prov/{token}/dir/{mac}/{name}` (nuova `PublicRoute`) e `<mac>-directory.xml` di Poly sulla rotta esistente; `000000000000-directory.xml` → 404; altri metodi 405 |
  | nomi | `yealink-{interni,rubrica,personali}.xml`, `snom-tbook.xml`, `snom-menu.xml`, `snom-dir-{elenco}.xml`, `snom-search-{elenco}.xml`, `phonebook.xml` (Grandstream), `fanvil.xml`, `directory.json`; ogni altro → 404 senza evento |
  | parametri | `q` ≤ 100 caratteri (oltre: elenco vuoto, 200); `page` 0-999 (oltre: 404); `list` del JSON ∈ `interni`, `rubrica`, `personali`, `tutte` |
  | produttore | formato servito solo al suo produttore, JSON a tutti; mancata corrispondenza 404 senza evento |
  | elenchi | `interni` (per numero), `rubrica` (`sort_key, _id`), `personali` (`sort_key, _id`); file uniti nell'ordine interni, personali, rubrica |
  | limiti | `max_entries` 1000 (50-5000); tetti (Task 1, `docs/progress/tasks/2026-12-07-prova-directory.md`): Yealink 1000 per elenco, Snom tbook 1000 voci `item`, Grandstream 1000, Fanvil **500**, Poly 500 **[ASSUNZIONE]**, JSON pagine di 200; Yealink `flash_time` = `max(3600, refresh_min × 60)`, Grandstream `P332` = `min(720, max(5, refresh_min))`, Snom input con `InputToken`, Fanvil senza chiavi nel `<sysConf>`, tasto Yealink `linekey.N.type = 22` con `xml_phonebook`, nessun tasto Grandstream, Fanvil e Poly; ricerca 50 per elenco; minibrowser 20 per pagina |
  | numero da comporre | interni come sono; E.164 del Paese del tenant → nazionale in cifre; altro E.164 → `00` + cifre; breve → cifre; poi `outside_prefix` (0-4 cifre) sui soli esterni |
  | impostazioni | `provisioning/_id: "directory"`: `enabled` (false), `extensions` (true), `shared` (true), `personal` (true), `max_entries` (1000), `refresh_min` (60, 15-1440), `outside_prefix` (""), `updated_at`, `updated_by`; accesa con tutti gli elenchi spenti: 422 |
  | scelta personale | `personal_settings.phone_directory: bool`, assente = `false` |
  | personali | solo HTTPS, linea 1, non postazione, utente legato esistente, scelta accesa, tenant `personal: true` |
  | canali | HTTP in chiaro come la configurazione (fidato + `allow_plain_http`), personali vuoti; `needs_secure_channel()` in HTTP → 403 `SECURE_CONFIG_REFUSED` e `last_refused`; TFTP → ERROR 1 senza evento |
  | risposte | `Cache-Control: private, no-cache`, `X-Content-Type-Options: nosniff`, `ETag: "<16 hex del SHA-256 del corpo>"`, 304 con `If-None-Match`; `text/xml; charset=utf-8` o `application/json; charset=utf-8` |
  | risorse | 8 costruzioni contemporanee (attesa 3 s, poi 503 `Retry-After: 5`); 120 richieste/minuto per (tenant, MAC), tetto 10 000 voci, 429 senza evento |
  | telefono | `last_directory {at, ip, format, scheme, entries, truncated, search, unchanged}` (al più 1/minuto salvo IP o formato cambiati); `last_personal {at, ip, user_id, entries}` solo con personali serviti non vuoti; avvisi `rubrica_tagliata`, `rubrica_mai_scaricata` |
  | profilo | `PhoneProfile.directory: Option<DirectoryLinks>`; `None` con la directory spenta e per Gigaset |
  | tasto | `KeyKind::Directory` (`{"type":"directory"}`), etichetta «Rubrica», `KeyAction::Directory`; spenta → `tasto_orfano` «rubrica per i telefoni spenta»; Poly → `tasto_orfano` «tasto non disponibile su questo modello» |
  | template | `directory` (`none` o oggetto), `directory.urls.{interni,rubrica,personali}`, `directory.url`, `directory.json_url`, `directory.refresh_min`; `keys[].action = "directory"` |
  | REST | `GET`/`PUT /{t}/provisioning/directory` (`Phones: Lettura`/`Scrittura`); `GET /{t}/phones/{mac}` con `last_directory`, avvisi e `directory.formats`; `GET /{t}/phones` con `last_directory_at`; `GET /{t}/me` con `settings.phone_directory` e `phone_directory_last`; `PUT /{t}/me/settings` con `phone_directory` |
  | TUI | `Op::DirectorySettingsGet`, `Op::DirectorySettingsSet` (`directory_settings_get`, `directory_settings_set`); nessuna operazione personale |
  | audit | `provisioning.directory.set`; `personal_settings.update` (pezzo 7) con `phone_directory`; nessuno per gli scaricamenti |
  | migrazioni | tenant 20: `up` nessuna scrittura; `down` `$unset` `last_directory`/`last_personal`, cancella `provisioning/directory`, `$unset` `personal_settings.phone_directory`, `$pull` dei tasti `directory` da `phones.keys` e `phone_key_templates.keys`; seed invariato (8) |
  | backup | nessuna collezione nuova; `every_collection_is_classified_exactly_once` invariato |
  | `check-security` | nessun controllo nuovo |
  | prova | sezione `16v` dopo la 16u, su debian-12 e alpine-3.22; interni 161, 162, 163 (postazione); utente `pd161`; telefoni T54W, D785, GRP2614, X4U, VVX 450 e un T54W sulla postazione; 27 casi |

## Ordine e parallelismo (nota per l'esecutore)

- Il **Task 1** (prove preliminari sulla documentazione, cancello del piano) viene da solo e può partire prima del riallineamento: non tocca il codice di produzione. I suoi «Vincoli per i task successivi» correggono i Valori marcati **[ASSUNZIONE]** prima del Task 2.
- Il **Task 2** (contratti: tipi, costanti, `RequestedFile::Directory`, rotta stub, `PublicRoute`, migrazione 20, stub delle funzioni) viene da solo, dopo il riallineamento su `develop` con i pezzi 4-7.
- Dopo il Task 2, **in parallelo** in worktree separati:
  - **Task 3** (dominio: `content.rs` e `store.rs` della directory, `PersonalSettings.phone_directory`) — tocca solo `provisioning/directory/content.rs`, `provisioning/directory/store.rs`, `contacts/personal.rs` (il solo campo) e i loro test;
  - **Task 4** (formati e generatori: `provisioning/directory/formats/`, le chiavi nei sei generatori, `keys.rs`, `custom.rs`, `masked_profile`) — tocca solo quei file, i loro test e gli snapshot nuovi.
  `provisioning/directory/mod.rs`, `catalog.rs`, `model.rs`, `migrations.rs` e le firme li scrive il Task 2: gli altri cambiano solo i corpi delle funzioni assegnate. Le suite Mongo girano una alla volta, sotto lucchetto.
- Il **Task 5** (server: `decide`, rotta, risposte, limiti, REST, `/me`, audit, `build_profile`, TFTP) dopo i Task 3 e 4, da solo.
- Il **Task 6** (web) e il **Task 7** (TUI) dopo il Task 5, **in parallelo**. Il Task 6 scrive e committa per primi i testi condivisi e i tipi delle server function (Step 1); il Task 7 parte da quel commit.
- Il **Task 8** (prova end-to-end 16v, documenti, chiusura della Fase 3) alla fine, da solo.

## Review Focus

1. **I personali solo a chi li ha concessi, solo in HTTPS, solo al telefono giusto**: condizioni di spec §8.1 tutte necessarie; linea 1, niente postazioni, utente esistente, scelta accesa, canale HTTPS; lettura solo con `ContactStore::personal`. Test nel Task 3 (`personal_list_needs_every_condition`, `personal_uses_store_only`), Task 5 (`personal_empty_over_plain_http`, `hot_desk_phone_never_gets_personal`, `other_phone_never_gets_my_contacts`, `tftp_never_serves_directory`), casi 7, 15, 17, 18.
2. **Stesse porte della configurazione**: token, MAC in inventario, produttore, reti del tenant, canale sicuro del pezzo 4, limitatore ed eventi sulle negative, corpi uguali (nessun oracolo), nessuna directory senza MAC. Test nel Task 5 (`directory_follows_decide_steps`, `no_directory_without_mac`, `wrong_vendor_is_404_without_event`, `secure_phone_directory_refused_over_http`, `negative_answers_are_indistinguishable`), casi 2, 11, 13, 14, 16, 23.
3. **Nessun segreto o dato personale fuori posto**: token mascherato in anteprima, `Debug` e log; `q`, nomi e numeri mai nei log, nell'audit o in `last_directory`; `last_personal` solo in `/me`. Test nel Task 4 (`preview_masks_directory_urls`, `profile_debug_masks_directory_urls`), Task 5 (`logs_carry_no_query_names_or_token`, `phone_detail_has_no_personal_fields`), casi 21, 22, 24.
4. **XML e JSON corretti contro nomi ostili e contro gli esempi del Task 1**: escape del formato, una voce per numero dove il formato lo vuole, limiti e taglio nell'ordine, numero da comporre. Test nel Task 4 (snapshot per formato con nome ostile, `formats_match_task1_fixtures`, `hostile_names_cannot_add_elements`), Task 3 (`dial_form_rules`, `truncation_order_and_flag`), casi 4, 5, 8-12.
5. **File invariati con la directory spenta e risorse limitate**: nessuno snapshot esistente cambia; SHA-256 uguale nella 16v; semaforo e secchiello per telefono; `ETag` e 304. Test nel Task 4 (`directory_none_keeps_files_identical`), Task 5 (`build_semaphore_503`, `per_phone_bucket_429`, `etag_and_304`, `twenty_thousand_contacts_under_300_ms`), casi 2, 20, 23, 27.

---

### Task 0: Riallineamento al nuovo processo di test e al pezzo 7

- [x] Merge del pezzo 7 riallineato e spostamento dei test nuovi in `tests/it/`
- [x] Clippy e fmt verdi
- [x] Comandi di test del piano letti come `packaging/dev/test.sh -p <crate> <modulo>::` (le suite `--test <nome>` sono moduli di `tests/it/`)

### Task 1: Prove preliminari (cancello del piano)

**Files:**
- Create: `docs/progress/tasks/2026-12-07-prova-directory.md`, `crates/yggdrasil-telephony/tests/fixtures/directory/yealink.xml`, `snom-tbook.xml`, `snom-directory.xml`, `snom-menu.xml`, `snom-input.xml`, `grandstream.xml`, `fanvil.xml`, `poly.xml`, `json.json` (ognuno con un commento in testa: fonte, versione del documento, assunzioni)

**Interfaces:**
- Consumes: spec §7 e §20.
- Produces: il documento della prova con una sezione per produttore (fonte e citazione testuale per ogni risposta, **[ASSUNZIONE]** dove la fonte manca), la tabella finale «chiave/elemento → valore confermato», i tetti di voci, i codici dei tasti, e i «Vincoli per i task successivi» (contraddizione o precisazione, correzione, task che la applica); i file d'esempio, oracoli dei test del Task 4.

- [x] **Step 1: Yealink** — rubrica remota (radice, `DirectoryEntry`, più `Telephone`, `label`), `remote_phonebook.data.N.url/name`, `features.remote_phonebook.enable`, `flash_time` e unità, segnaposto `#SEARCH` e ricerca vuota, tetto, `linekey.N.type` della rubrica remota e `value`, basi W-series. Scrivere `yealink.xml`.
- [x] **Step 2: Snom** — tbook (`complete`, campi, `number_type`, tetto, caricamento da URL con `setting-files` o altro), `SnomIPPhoneMenu`, `SnomIPPhoneDirectory` con `SoftKeyItem`, `SnomIPPhoneInput` con `QueryStringParam` (come il telefono compone la query), `dkey_directory` e `fkey` `url`. Scrivere i quattro file Snom.
- [x] **Step 3: Grandstream** — `AddressBook` (gruppi, tipi, `accountindex`), `P330`/`P331`/`P332`, nome del file aggiunto al percorso, «sostituisci», modalità VPK/MPK della rubrica per GRP e GXP, tetto. Scrivere `grandstream.xml`.
- [x] **Step 4: Fanvil e Poly** — Fanvil X-U: formato, chiavi del `<sysConf>`, uno o più URL con nome, tipo DSS, tetto; Poly: campi di `<item>`, `feature.directory.enabled`, `dir.local.readonly`, `PUT` rifiutato, tetto VVX/Edge E, tasto. Scrivere `fanvil.xml` e `poly.xml`.
- [x] **Step 5: Comune e JSON** — `If-None-Match` e `Cache-Control: no-cache` per produttore; scrivere `json.json` dallo schema della spec §7.8. Verificare con `python3 -c 'import xml.etree.ElementTree as E,sys; [E.parse(f) for f in sys.argv[1:]]' crates/yggdrasil-telephony/tests/fixtures/directory/*.xml` (atteso: nessun errore).
- [x] **Step 6: Vincoli e spec.** Scrivere i «Vincoli per i task successivi»; se un produttore non documenta una rubrica remota, toglierlo dalla spec (§20) e dal piano nello stesso commit, con la riga nel backlog. Aggiornare i Valori di questo piano marcati **[ASSUNZIONE]**.
- [x] **Step 7: Commit** `test: prove preliminari della directory per i telefoni`.

### Task 2: Contratti — tipi, rotta, migrazione 20 e cablaggio

**Files:**
- Create: `crates/yggdrasil-telephony/src/provisioning/directory/mod.rs` (tipi e costanti veri), `content.rs`, `store.rs`, `formats/mod.rs`, `formats/{yealink,snom,grandstream,fanvil,poly,json}.rs` (stub), `crates/yggdrasil-server/src/provisioning/directory.rs` (rotta e handler stub)
- Modify: `crates/yggdrasil-telephony/src/provisioning/mod.rs`, `catalog.rs` (`RequestedFile::Directory`, `<mac>-directory.xml` riconosciuto per Poly, `000000000000-directory.xml` ancora `None`), `model.rs` (`PhoneProfile.directory`, `Phone.last_directory`, `Phone.last_personal`, avvisi), `keys.rs` (`KeyKind::Directory`, `KeyAction::Directory` con risoluzione stub), `crates/yggdrasil-telephony/src/contacts/personal.rs` (`PersonalSettings.phone_directory`, `serde(default)`), `crates/yggdrasil-telephony/src/migrations.rs` (20), `crates/yggdrasil-server/src/provisioning/mod.rs` (`ProvisioningShared`: semaforo da 8 e secchiello per telefono), `fetch.rs` (firma del ramo `Directory`, stub che risponde 404), `http.rs` (`masked_path` per `dir/`, montaggio della rotta), `lib.rs`
- Test: unitari in `directory/mod.rs`, `catalog.rs`, `model.rs`, `keys.rs`; `crates/yggdrasil-telephony/tests/directory_store.rs` (nuovo, Mongo); `crates/yggdrasil-server/tests/public_routes.rs` (insieme aggiornato); `crates/yggdrasil-server/tests/provisioning_http.rs` (solo test nuovi in fondo)

**Interfaces:**
- Consumes: pezzo 5 (`Channel`, `Asked`, `Decision`, `decide`, `apply_refusal`), pezzo 6 (`ContactStore::shared`, `NumberType`, `fold`), pezzo 7 (`personal::linked_user`, `PersonalSettings`, `ContactStore::personal`).
- Produces (in `yggdrasil_telephony::provisioning::directory`):
  - `enum DirectoryList { Interni, Rubrica, Personali }`, `enum JsonList { Interni, Rubrica, Personali, Tutte }`, `enum DirectoryFormat { YealinkList(DirectoryList), SnomTbook, SnomMenu, SnomDir(DirectoryList), SnomSearch(DirectoryList), Grandstream, Fanvil, Poly, Json }` con `parse(name) -> Option<Self>`, `vendor() -> Option<Vendor>` (`None` per il JSON), `log_name()`;
  - `struct DirectoryEntry { list, name, first_name, last_name, company, numbers: Vec<DialNumber> }`, `struct DialNumber { kind: NumberKind, dial: String }` (`NumberKind` = `interno` più i tipi del pezzo 6);
  - `struct DirectorySettings` (Valori, `Default` coerente), `struct DirectoryLinks { lists: Vec<(DirectoryList, String)>, single: Option<String>, json_url: String, refresh_min: u32, https: bool }` con `Debug` mascherato, `struct LastDirectory`, `struct LastPersonal`, `struct DirectoryQuery { q: Option<String>, page: u16, list: JsonList }`;
  - costanti `MAX_ENTRIES_DEFAULT = 1000`, `MAX_ENTRIES_MIN = 50`, `MAX_ENTRIES_MAX = 5000`, `SEARCH_RESULTS = 50`, `SNOM_PAGE = 20`, `JSON_PAGE = 200`, `MAX_QUERY = 100`, `MAX_PAGE = 999`, `BUILD_PERMITS = 8`, `PER_PHONE_PER_MIN = 120`, tetti per formato (Valori, corretti dal Task 1);
  - firme (stub): `content::dial_form(number, key, country, outside_prefix) -> Option<String>`, `content::extension_entries(extensions, q, limit) -> (Vec<DirectoryEntry>, bool)`, `content::merge(lists, limit) -> (Vec<DirectoryEntry>, bool)`, `store::load_directory_settings(db)`, `store::save_directory_settings(db, &DirectorySettings, by)`, `store::record_directory(db, mac, &LastDirectory)`, `store::record_personal(db, mac, &LastPersonal)`, `store::personal_owner(db, phone) -> Result<Option<String>>` (condizioni 2-4 della spec §8.1), `store::build_lists(db, settings, phone, owner, query, country) -> Result<Built>`; `formats::render(format, &Built, &RenderCtx) -> GeneratedFile`.
- Produces (server): rotta `GET|HEAD /_prov/{token}/dir/{mac}/{name}` dentro lo stesso strato di `ClientAddr` e firewall di `/_prov/{token}/{file}`, `PublicRoute` con il motivo della spec §9.1; `masked_path_dir(mac, name)` senza query; `ProvisioningShared.directory_builds: Arc<Semaphore>` e `directory_bucket`.
- Produces (dati): migrazione 20 vera (Valori); `Phone.last_directory` e `Phone.last_personal` con `serde(default, skip_serializing_if)`.

- [x] **Step 1: Scrivere i test falliti:** `directory_format_parse_names` (ogni nome dei Valori, maiuscole rifiutate, `..`, nomi inventati), `poly_directory_name_is_recognized_and_common_is_not`, `json_list_serde`, `directory_settings_defaults_and_serde`, `last_directory_round_trip`, `phone_without_new_fields_reads_as_before`, `key_kind_directory_serde`, `personal_settings_phone_directory_absent_is_false`, `directory_links_debug_masks_token`; (`directory_store.rs`) `migration_20_up_is_noop_and_down_cleans` (con tasti `directory` in un telefono e in un modello, `last_*`, documento `directory`, `phone_directory`); (`public_routes.rs`) l'insieme con la rotta nuova; (`provisioning_http.rs`, nuovi) `directory_route_exists_and_is_404_while_stubbed`, `directory_route_rejects_post_with_405`, `masked_path_dir_has_no_query`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib provisioning`, poi `… --lib contacts`, poi sotto lucchetto, una alla volta, `… -p yggdrasil-telephony --test directory_store`, `… -p yggdrasil-server --test public_routes`, `… --test provisioning_http`. Atteso: FAIL.
- [x] **Step 3: Implementare** tipi, parse, campi, migrazione, rotta e stub. Nessun comportamento visibile cambia salvo la rotta nuova che risponde 404.
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto `--test provisioning_routing`, `--test phones_api`, `--test personal_api`, e `… -p yggdrasil-telephony --test provisioning_files`, `--test provisioning_yealink`, `--test provisioning_snom`, `--test provisioning_poly`, `--test provisioning_grandstream`, `--test provisioning_fanvil`. Atteso: PASS, nessun `.snap` modificato, asserzioni esistenti invariate salvo l'insieme di `public_routes` (elencato nel commit).
- [x] **Step 5: Commit** `feat: contratti della directory per i telefoni`.

### Task 3: Dominio — elenchi, numero da comporre, impostazioni e accesso registrato (parallelo al Task 4)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/directory/content.rs`, `crates/yggdrasil-telephony/src/provisioning/directory/store.rs`
- Test: unitari in `content.rs`; `crates/yggdrasil-telephony/tests/directory_store.rs` (Mongo)

**Interfaces:**
- Consumes: Task 2 (tipi, firme), pezzo 6 (`number_key`, `NumberType`, `fold`, ricerca, `ContactStore::shared(db).directory(limit, q)`, `default_country`), pezzo 7 (`ContactStore::personal(db, owner).directory(limit, q)`, `linked_user`, `load_personal_settings`).
- Produces: le funzioni del Task 2 vere secondo la spec §7.1, §7.9, §7.10, §8.1, §10.1, §11: `dial_form` con le quattro regole e il prefisso solo per gli esterni; interni ordinati per numero con la ricerca sul nome piegato e sulle cifre; `merge` nell'ordine interni, personali, rubrica con `truncated`; `personal_owner` con le condizioni 2-4 (linea 1, non postazione, utente esistente) e la scelta `phone_directory`; `build_lists` che legge solo gli elenchi accesi dal tenant e i personali solo da `ContactStore::personal`; validazione delle impostazioni (422 con `field`); `record_directory` e `record_personal` al più una volta al minuto salvo IP o formato cambiati, `last_personal` con `user_id`.

- [x] **Step 1: Scrivere i test falliti:** (unitari) `dial_form_rules` (nazionale per il Paese del tenant, `00` per gli altri, breve, prefisso solo sugli esterni, interni invariati, nessun `+` in uscita), `extension_search_by_name_and_digits`, `truncation_order_and_flag`, `entry_without_dialable_number_is_dropped`, `names_are_capped_and_control_free`; (`directory_store.rs`) `settings_validation_and_save` (limiti, `outside_prefix`, tutti gli elenchi spenti → errore), `personal_list_needs_every_condition` (tenant, linea 1, postazione, utente cancellato, scelta spenta: vuoto), `personal_uses_store_only` (due utenti: l'elenco di uno non contiene mai i contatti dell'altro), `shared_search_matches_piece6_semantics`, `record_directory_throttled_like_last_fetch`, `record_personal_carries_user_id`, `lists_respect_tenant_switches`, `twenty_thousand_contacts_limited_query` (20 000 contatti, `build_lists` con limite 1000 sotto 300 ms, ricerca sotto 100 ms; misura stampata).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib provisioning::directory`, poi sotto lucchetto `… -p yggdrasil-telephony --test directory_store`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto `… -p yggdrasil-telephony --test personal_store`, `--test contacts_store` e `… -p yggdrasil-telephony --test personal_sources`. Atteso: PASS; `personal_sources` verde senza aggiungere file all'elenco ammesso.
- [x] **Step 5: Commit** `feat: elenchi della directory per i telefoni`.

### Task 4: Formati, generatori, tasto e template (parallelo al Task 3)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/directory/formats/*.rs`, `crates/yggdrasil-telephony/src/provisioning/{yealink,snom,grandstream,fanvil,poly}.rs` (chiavi della directory solo con `directory: Some`), `keys.rs` (risoluzione di `Directory` e avvisi), `custom.rs` (variabili `directory` e `keys[].action = "directory"`), `mod.rs` (`masked_profile` sugli URL della directory)
- Create: `crates/yggdrasil-telephony/tests/directory_formats.rs`, snapshot nuovi in `crates/yggdrasil-telephony/tests/snapshots/directory_formats__*.snap` e `provisioning_*__*directory*.snap`
- Test: `directory_formats.rs`; nelle suite dei generatori e in `provisioning_custom.rs` solo test nuovi in fondo

**Interfaces:**
- Consumes: Task 1 (file d'esempio e vincoli), Task 2 (tipi), pezzo 3 (escape per formato, `xml_escape`, `yealink_value`).
- Produces:
  - `formats::render` per ogni formato della spec §7.3-7.8 (una voce per numero dove il formato lo chiede, tipi mappati, paginazione Snom con «Avanti», menu con i soli elenchi presenti, JSON con lo schema), XML con `xml_escape` e senza caratteri di controllo;
  - le chiavi della directory nei generatori (Yealink `remote_phonebook.*` per elenco e `flash_time`; Snom `setting-files` e `dkey_directory`; Grandstream `P330`/`P331`/`P332`; Fanvil e Poly dal Task 1), nessuna riga con `directory: None`;
  - `KeyAction::Directory` per produttore secondo il Task 1, `tasto_orfano` con la directory spenta e su Poly;
  - variabili dei template e `masked_profile`/`Debug` che mascherano ogni URL della directory.

- [x] **Step 1: Scrivere i test falliti:** (`directory_formats.rs`) snapshot per ogni formato con un nome ostile (virgolette, `<`, `&`, ritorni a capo, `%`, Unicode) e un contatto con quattro numeri; `formats_match_task1_fixtures` (stessa struttura degli esempi del Task 1: radice, elementi, attributi), `hostile_names_cannot_add_elements` (il conteggio degli elementi non cambia con un nome che contiene XML), `snom_pages_and_next_key`, `snom_menu_lists_only_present_lists`, `json_schema_fields_and_no_email`, `one_item_per_number_where_required`; (suite dei generatori) `directory_none_keeps_files_identical` (ogni generatore, confronto byte per byte con il profilo senza directory), `directory_keys_per_vendor` (snapshot nuovi del caso acceso, con `personali` presente e assente), `directory_key_per_vendor` e `directory_key_orphan_when_off_or_poly`; (`provisioning_custom.rs`) `directory_variables_render_and_escape`, `preview_masks_directory_urls`, `profile_debug_masks_directory_urls`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test directory_formats`, poi `… --test provisioning_yealink`, `--test provisioning_snom`, `--test provisioning_grandstream`, `--test provisioning_fanvil`, `--test provisioning_poly`, `--test provisioning_custom`, `--test provisioning_files`. Atteso: FAIL.
- [x] **Step 3: Implementare.** Accettare con `cargo insta review` **solo** gli snapshot nuovi; leggere ognuno contro gli esempi del Task 1.
- [x] **Step 4: Eseguire** lo Step 2, poi `… --test provisioning_tls`, `--test provisioning_firmware` e `… --lib provisioning`. Atteso: PASS; `git status` non mostra `.snap` esistenti modificati.
- [x] **Step 5: Commit** `feat: formati della directory e chiavi nei file dei telefoni`.

### Task 5: Server — rotta, decisione, risposte, REST e TFTP

**Files:**
- Modify: `crates/yggdrasil-server/src/provisioning/fetch.rs` (ramo `Directory` di `decide`), `crates/yggdrasil-server/src/provisioning/directory.rs` (handler, query, `ETag`/304, semaforo, secchiello, scrittura di `last_directory`/`last_personal`), `http.rs` (traduzione), `profile.rs` (`DirectoryLinks` in `build_profile`), `rest.rs` (`GET`/`PUT /{t}/provisioning/directory`, dettaglio ed elenco dei telefoni, avvisi), `crates/yggdrasil-server/src/services/phones.rs`, `services/audit.rs` (costante), `crates/yggdrasil-server/src/personal/rest.rs` e `services/personal_contacts.rs` (`phone_directory`, `phone_directory_last`), `crates/yggdrasil-server/src/tftp/` (rifiuto della directory)
- Create: `crates/yggdrasil-server/tests/directory_http.rs` (Mongo)
- Test: `directory_http.rs`; `provisioning_http.rs`, `phones_api.rs`, `personal_api.rs`, `tftp*.rs` del pezzo 5 solo eseguiti, con test nuovi solo in fondo

**Interfaces:**
- Consumes: Task 3 (elenchi, impostazioni, registri), Task 4 (formati, chiavi, profilo), pezzo 4 (`needs_secure_channel`, `SECURE_CONFIG_REFUSED`, `record_refused`), pezzo 5 (`Channel`, `apply_refusal`, server TFTP), pezzo 7 (`SelfRoute`, `GET /{t}/me`, `PUT /{t}/me/settings`).
- Produces:
  - `decide` con i passi della spec §9.2 per la directory (passi 1-7 comuni, TFTP, directory o elenco spenti, telefono assente come file con MAC sconosciuto, produttore, canale sicuro, risorse), le negative tutte da `apply_refusal`;
  - risposte con le intestazioni dei Valori, `ETag` e 304, `last_directory` (anche col 304, `unchanged: true`) e `last_personal`;
  - `build_profile` con `DirectoryLinks` (elenchi accesi, riga dei personali secondo spec §7.3 e Ruling 11, URL `http` se `public_url` lo è);
  - REST della spec §13 con audit `provisioning.directory.set`; dettaglio del telefono senza campi personali; `/me` con `phone_directory` e `phone_directory_last` (solo `last_personal` con il proprio `user_id`);
  - TFTP: un nome di directory → ERROR 1 senza evento.

- [x] **Step 1: Scrivere i test falliti** (`directory_http.rs`): `directory_follows_decide_steps` (schema, token malformato e sconosciuto con evento, tenant sospeso, provisioning spento, reti del tenant con `last_refused`), `no_directory_without_mac`, `wrong_vendor_is_404_without_event`, `unknown_mac_is_noted`, `negative_answers_are_indistinguishable` (corpo e intestazioni uguali), `directory_off_and_list_off_are_404`, `serves_each_format_with_headers`, `etag_and_304` (anche `last_directory.unchanged`), `personal_empty_over_plain_http`, `secure_phone_directory_refused_over_http`, `hot_desk_phone_never_gets_personal`, `other_phone_never_gets_my_contacts`, `consent_toggle_does_not_change_config` (SHA-256 del `<mac>.cfg` uguale), `query_limits` (`q` di 101 caratteri, `page` 1000), `build_semaphore_503`, `per_phone_bucket_429`, `twenty_thousand_contacts_under_300_ms` (richiesta HTTP intera), `logs_carry_no_query_names_or_token` (log catturato), `phone_detail_has_no_personal_fields`, `rubrica_tagliata_and_mai_scaricata_warnings`, `settings_rest_permissions_and_audit` (200/403/422, token mascherato senza `Scrittura`), `me_reports_phone_directory_last_only_for_self`, `tenant_isolation_of_directory`; (test nuovi in fondo alla suite TFTP del pezzo 5) `tftp_never_serves_directory`.
- [x] **Step 2: Eseguire** sotto lucchetto `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test directory_http`, poi la suite TFTP. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto, una alla volta, `--test provisioning_http`, `--test provisioning_routing`, `--test phones_api`, `--test personal_api`, `--test public_routes`, `--test backup_mongo`. Atteso: PASS, asserzioni esistenti invariate.
- [x] **Step 4b: `PUT /me/settings` e la pagina «I miei contatti» non azzerano `phone_directory`** (campo assente = resta; oggi il documento delle impostazioni personali viene sostituito intero): test e correzione.
- [x] **Step 5: Commit** `feat: directory servita ai telefoni`.

### Task 6: Pannello web (parallelo al Task 7)

**Files:**
- Modify: `crates/yggdrasil-ui/src/phones.rs` (testi), il modulo dei testi personali del pezzo 7 (`crates/yggdrasil-ui/src/personal_contacts.rs`), `crates/yggdrasil-ui/src/server/phones.rs` (server function e viste), `crates/yggdrasil-ui/src/pages/provisioning.rs` (card), `crates/yggdrasil-ui/src/pages/phones.rs` (riquadro «Rubrica»), `crates/yggdrasil-ui/src/pages/phone_keys.rs` (tipo «Rubrica»), la pagina «I miei contatti» del pezzo 7, `crates/yggdrasil-ui/src/server/manage.rs` (`MANAGE_MESSAGES`), `crates/yggdrasil-server/src/ui_phones.rs`, `crates/yggdrasil-server/src/ui_personal_contacts.rs`, `crates/yggdrasil-server/src/ui_auth.rs` (`UI_SERVER_FNS`)
- Test: `crates/yggdrasil-server/tests/ui_phones.rs` e `ui_personal_contacts.rs` (test nuovi in fondo), `ui_server_fn_access.rs`, `ui_routes_declared.rs`, `crates/yggdrasil-ui/tests/no_raw_controls.rs`, `security_text.rs`, `ssr.rs`

**Interfaces:**
- Consumes: Task 5 (servizi e viste).
- Produces: in `yggdrasil_ui::phones` almeno `DIRECTORY_CARD = "Rubrica sui telefoni"`, `DIRECTORY_ENABLE`, `DIRECTORY_LISTS`, `DIRECTORY_MAX_ENTRIES`, `DIRECTORY_REFRESH`, `DIRECTORY_OUTSIDE_PREFIX`, `DIRECTORY_SNOM_TBOOK_WARNING`, `DIRECTORY_PLAIN_HTTP_WARNING`, `DIRECTORY_NO_LISTS`, `DIRECTORY_LAST`, `DIRECTORY_TRUNCATED`, `DIRECTORY_NEVER`, `KEY_DIRECTORY = "Rubrica"`; nei testi personali `PHONE_DIRECTORY_SWITCH = "Mostra i miei contatti sul telefono"`, `PHONE_DIRECTORY_HELP` (testo della spec §8.2), `PHONE_DIRECTORY_LAST`, `PHONE_DIRECTORY_UNAVAILABLE`. Tutti i messaggi che arrivano al browser in `MANAGE_MESSAGES`.

- [x] **Step 1: Scrivere e committare per primi** i testi di `yggdrasil-ui` e i tipi delle server function (commit `feat: testi condivisi della directory per i telefoni`): il Task 7 parte da qui.
- [x] **Step 2: Scrivere i test falliti:** (`ui_phones.rs`) card «Rubrica sui telefoni» con i valori, salvataggio con `Phones: Scrittura` e rifiuto con `Lettura`, 422 con il campo, Alert del tbook e dell'HTTP; riquadro «Rubrica» del telefono con l'ultimo scaricamento e gli avvisi, senza campi personali; tipo «Rubrica» nei tasti; (`ui_personal_contacts.rs`) Switch con il testo di §8.2, disattivato senza interno, con postazione e con i personali spenti dal tenant; ultimo scaricamento solo per sé; (`ui_server_fn_access.rs`) le voci nuove; (`security_text.rs`) i testi nuovi in `MANAGE_MESSAGES`.
- [x] **Step 3: Eseguire** sotto lucchetto `… --test ui_phones`, `--test ui_personal_contacts`, `--test ui_server_fn_access`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test ui_routes_declared`, `… -p yggdrasil-ui --test no_raw_controls`, `… -p yggdrasil-ui --test security_text` e `… -p yggdrasil-ui --test ssr`. Atteso: FAIL.
- [x] **Step 4: Implementare** con Card, Switch, Input, Select, Badge, Table, Button, Alert e toast Sonner, a tutta larghezza.
- [x] **Step 5: Eseguire i test.** Atteso: PASS. Screenshot chiaro e scuro a 1440 e a 390 della card (spenta, accesa, con Alert), del riquadro del telefono (mai scaricata, tagliata), della pagina dei tasti con «Rubrica» e di «I miei contatti» con lo Switch (acceso, spento, non disponibile); guardati, correggere quello che si taglia o esce dalla scheda.
- [x] **Step 6: Commit** `feat: directory per i telefoni nel pannello`.

### Task 7: TUI (parallelo al Task 6, dopo il suo Step 1)

**Files:**
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `crates/yggdrasil-tui/src/ui/provisioning.rs`, `crates/yggdrasil-tui/src/ui/phones.rs`, `crates/yggdrasil-tui/src/ui/phone_keys.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`
- Test: `crates/yggdrasil-tui/tests/render_manage.rs` (test nuovi in fondo), `crates/yggdrasil-server/tests/tui_channel.rs` (Mongo, test nuovi in fondo)

**Interfaces:**
- Consumes: Task 5 (servizi), Task 6 Step 1 (testi).
- Produces: `Op::DirectorySettingsGet`, `Op::DirectorySettingsSet { settings }` con i nomi `directory_settings_get` e `directory_settings_set` in `Op::name`; form «Rubrica sui telefoni» nella schermata «Provisioning»; «Ultimo scaricamento della rubrica» e avvisi nel dettaglio del telefono; tipo «Rubrica» nei tasti.

- [x] **Step 1: Scrivere i test falliti:** render del form (spenta e accesa), del dettaglio del telefono con l'ultimo scaricamento e con «mai scaricata», del tipo «Rubrica»; in `tui_channel.rs` le due operazioni con gli stessi codici e messaggi della REST (422 con il campo), rifiutate senza `Phones: Scrittura` (la lettura con `Lettura`), e nessuna operazione personale nuova (un `phone_directory_set` dà l'errore di operazione sconosciuta).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-tui --test render_manage`, poi sotto lucchetto `… -p yggdrasil-server --test tui_channel`. Atteso: FAIL.
- [x] **Step 3: Implementare** con i testi di `yggdrasil-ui`.
- [x] **Step 4: Eseguire i test.** Atteso: PASS.
- [x] **Step 5: Commit** `feat: directory per i telefoni nella TUI`.

### Task 8: Prova end-to-end 16v, documenti e chiusura della Fase 3

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16v` dopo la 16u, prima dei controlli finali sui permessi dei file), `README.md`, `packaging/README.md`, `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`
- Create: `packaging/test/directory16v/` (script di validazione XML con `xmllint` o `python3 -I`, confronto della struttura con gli esempi del Task 1)

**Interfaces:**
- Consumes: tutto.
- Produces: la sezione 16v con i 27 casi della spec §19; interni 161-163, utente `pd161`, sei telefoni, contatti `Prova16v NN`, impostazioni e file ripuliti a fine sezione (numeri, MAC, nomi e utenti verificati liberi rispetto a 16a-16u prima di scriverla); la roadmap con la Fase 3 chiusa.

- [ ] **Step 1: Scrivere la sezione 16v**: preparazione (SHA-256 dei file di configurazione dei sei telefoni con la directory spenta, interni, utente, legame, telefoni, contatti) e i 27 casi; il caso 17 solo con il TFTP acceso come nella 16s; il caso 23 conta le richieste con un ciclo di `curl`; il caso 24 cerca nomi e numeri dei contatti personali di prova, `bianchi`, `7654321` e il token nel log del servizio e in `audit_log`.
- [ ] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [ ] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0, 16a-16v verdi.
- [ ] **Step 4: Lo stesso su `alpine-3.22`.** Atteso: exit 0, 16a-16v verdi.
- [ ] **Step 5: Eseguire i test per crate e per suite, uno alla volta** (mai l'intera workspace), più clippy e fmt. Atteso: 0 falliti, nessun container rimasto, nessun `.snap` esistente modificato.
- [ ] **Step 6: Aggiornare README e `packaging/README.md`** («Rubrica sui telefoni» della spec §21, con lo schema JSON e gli URL per produttore).
- [ ] **Step 7: Chiudere la Fase 3 in `docs/roadmap.md`**: voce del pezzo 8 con esiti e numero di verifiche per sistema, poi una voce «Fase 3 chiusa» con la tabella dei criteri d'uscita della spec §23 compilata con le sezioni verdi, le eccezioni dichiarate (personali non in TUI, utenti oltre al primo in MongoDB, personali non sulle postazioni, Plug-and-Play nella Fase 11, nessun telefono fisico) e la lista delle prove a mano su hardware per il report del mattino; aggiornare JOURNAL e STATE con i Ruling di questo piano.
- [ ] **Screenshot chiaro e scuro** della card «Rubrica sui telefoni», della card «Rubrica» nel dettaglio del telefono e dello Switch in «I miei contatti» (sito ricostruito con `packaging/ui/build-site.sh`, chromium headless), controllati contro le regole rust-ui.
- [ ] **Step 8: Commit** `test: prova end-to-end della directory per i telefoni e chiusura della Fase 3`.

---

## Ruling del piano

1. Ruling: Task 1 come ricerca sulla documentazione con file d'esempio che diventano oracoli dei test — senza hardware è l'unica verifica dei formati prima di costruire, come lo Step 3 del pezzo 5 — costo: le parti **[ASSUNZIONE]** si confermano solo sul telefono.
2. Ruling: il Task 1 parte prima del riallineamento, il Task 2 solo dopo i merge dei pezzi 4-7 — la ricerca non tocca il codice; i contratti dipendono da `fetch.rs`, `ContactStore::personal` e dalla migrazione 19 — costo: il codice aspetta quattro merge.
3. Ruling: Task 3 (dominio) e Task 4 (formati e generatori) in parallelo con file separati — i formati lavorano su `DirectoryEntry` del Task 2 e non leggono il database — costo: l'incastro fra elenchi e formati si prova solo nel Task 5.
4. Ruling: un solo task server (Task 5) per rotta, `decide`, REST, `/me` e TFTP — toccano tutti `fetch.rs` e i servizi dei telefoni, e la riservatezza si prova meglio in una suite sola — costo: un task lungo.
5. Ruling: nessuno snapshot esistente può cambiare; quelli nuovi si accettano uno per uno contro gli esempi del Task 1 — la directory spenta deve lasciare i file identici — costo: profili dei test esistenti da non toccare.
6. Ruling: suite nuove (`directory_store`, `directory_formats`, `directory_http`) e solo test nuovi in fondo alle suite esistenti — le asserzioni esistenti restano la prova della compatibilità — costo: tre file di test in più.
7. Ruling: la chiusura della Fase 3 (roadmap con la tabella dei criteri) sta nel Task 8 — serve l'esito della 16v e delle sezioni precedenti verdi insieme — costo nullo.
8. Ruling: nessuna ondata finale di revisione pianificata in anticipo — si aggiunge come Task 9 solo se la revisione finale trova problemi, come nei pezzi 3-7 — costo nullo.
