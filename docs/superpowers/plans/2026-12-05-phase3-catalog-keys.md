# Catalogo dei modelli e tasti programmabili (Fase 3, pezzo 2) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** generatori puri per Grandstream (GRP, GXP), Fanvil (X), Poly (VVX, Edge E), Gigaset (basi DECT N-series) e basi DECT Yealink (W-series); catalogo dei modelli con linee, tasti e moduli di espansione; linee in più per telefono; tasti programmabili (linea, BLF, parcheggio, chiamata rapida, codici di servizio) per telefono e per modello del tenant; impostazioni del telefono ereditate dal tenant con override; gestione da REST, web, TUI e audit; prova end-to-end 16p.

**Architecture:**
- **Dominio** in `crates/yggdrasil-telephony/src/provisioning/`: `catalog.rs` cresce (produttori, `DeviceKind`, linee, tasti, espansione, nomi ambigui); file nuovi `keys.rs` (tasti, validazione, risoluzione), `settings.rs` (impostazioni del telefono ed ereditarietà), `templates.rs` (archivio dei modelli dei tasti), `grandstream.rs`, `fanvil.rs`, `poly.rs`, `gigaset.rs`; `model.rs` (`PhoneProfile` con `accounts`), `store.rs` (linee in più), `yealink.rs` e `snom.rs` (tasti, linee, DECT).
- **Server**: `crates/yggdrasil-server/src/provisioning/profile.rs` costruisce il profilo una sola volta per la rotta pubblica e per l'anteprima; `http.rs` usa i candidati dei nomi ambigui e il file secondario Poly; `services/phones.rs` e `provisioning/rest.rs` portano tasti, modelli e impostazioni.
- **UI e TUI** sul modello del pezzo 1: testi condivisi in `crates/yggdrasil-ui/src/phones.rs`; catalogo letto dal server, non più copiato.

**Tech Stack:** Rust (Axum 0.8, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `insta` e `quick-xml` (già dipendenze di sviluppo di `yggdrasil-telephony`), `jiff` (già presente), Asterisk 22, SIPp e python3 nei container della prova.

**Spec:** `docs/superpowers/specs/2026-12-05-phase3-catalog-keys-design.md` (autorità). Se l'esecutore la sposta, aggiorna questo riferimento nello stesso commit.

## Global Constraints

- **Git**
  - Branch `feat/phase3-catalog-keys` da `develop` (spec e piano sono il primo commit).
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON come nella spec (`grandstream`, `fanvil`, `poly`, `gigaset`, `desk`, `dect_base`, `inherit`, `custom`, `line`, `blf`, `park`, `speed_dial`, `service`, `hotdesk_login`, `hotdesk_logout`, `queue_toggle`, `queue_pause`, `voicemail`, `h24`, `h12`, `default`, `ring1`…`ring5`).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!`/`todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings` puliti, in due chiamate separate.
- **Test**
  - Sempre `timeout -s KILL 900` davanti a cargo.
  - Mai `cargo test` sull'intera workspace o su tutti i test del server: un crate, un file di test o `--lib` alla volta.
  - Mai `cargo test` in background, mai due suite insieme, mai due comandi cargo nello stesso comando.
  - Ogni comando cargo con `TMPDIR=$PWD/target/tmp`. Ogni suite con MongoDB (testcontainers) sotto lucchetto e con 4 thread, una alla volta, per esempio:
    `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test phones_api`
  - Zero container testcontainers rimasti a fine task (`docker ps --filter label=org.testcontainers=true -q` vuoto). Negli agenti in parallelo nessun test con testcontainers nello stesso momento: chi arriva dopo aspetta il lucchetto.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Worktree con il proprio `target/`: mai `CARGO_TARGET_DIR` condiviso fra checkout. Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC e `install.sh` non cambiano.
- **Segreti:**
  - Password SIP (di ogni linea) e token di provisioning mai in log, audit, eventi di sicurezza, messaggi d'errore, risposte REST né nell'HTML delle pagine.
  - **`Debug` scritto a mano dal primo commit** su ogni tipo nuovo o cambiato che porta una password o un token (`LineAccount`, `PhoneProfile`, `Extension`, e ogni vista con l'URL del token): la password diventa `********`, l'URL passa da `mask_url`. Ogni tipo ha un test `…_debug_hides_secrets` che formatta con `{:?}` e `{:#?}` e cerca la password e il token.
  - Nessun `#[derive(Debug)]` su una struct che contiene `Account`, `LineAccount` o un token.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI in `crates/yggdrasil-ui/src/phones.rs`. Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Compatibilità del pezzo 1:** gli snapshot `insta` del pezzo 1 (`crates/yggdrasil-telephony/tests/snapshots/provisioning_files__*.snap`) non cambiano in nessun task. Un `.snap` del pezzo 1 modificato è un errore, non un aggiornamento da accettare.
- **Valori**

  | Voce | Valore |
  |---|---|
  | produttori | `yealink`, `snom`, `grandstream`, `fanvil`, `poly`, `gigaset` |
  | tipi di apparecchio | `desk`, `dect_base` |
  | catalogo | tabella §7.1 della spec, corretta dal Task 1 |
  | nomi ambigui | `<mac>.cfg` → Yealink, Fanvil, Poly; `<mac>.xml` → Snom, Gigaset |
  | Poly | master `000000000000.cfg` e `<mac>.cfg` senza segreti, `CONFIG_FILES="[PHONE_MAC_ADDRESS]-yggdrasil.cfg"`; file con la password `<mac>-yggdrasil.cfg` |
  | Grandstream | `cfg<mac>.xml` con la password; comune `cfg<modello minuscolo>.xml` |
  | campi nuovi del telefono | `extra_lines [{line, extension}]` (linea 2…linee del modello), `expansion_modules` (0…massimo), `overrides {language?, timezone?, time_format?, ringtone?}`, `keys` (`null` = modello del tenant) |
  | tasto | `{module (0 = telefono), index (da 1), kind {type, …}, label?}`; etichetta al massimo 20 caratteri senza controllo; numero della chiamata rapida `^[0-9*#+]{1,32}$` |
  | codici di servizio | `hotdesk_login` `*11`, `hotdesk_logout` `*12`, `queue_toggle` `*45`, `queue_pause` `*46`, `voicemail` `*97` |
  | etichette predefinite | «Linea N», nome dell'interno (20 caratteri), «Parcheggio N», il numero, «Accedi postazione», «Esci postazione», «Code», «Pausa code», «Segreteria» |
  | collezione nuova | `phone_key_templates` (`_id: "<vendor>/<modello>"`, `keys`, `updated_at`), inclusa nel backup |
  | impostazioni nuove del tenant | in `provisioning.settings`: `timezone` (assente = `TenantSettings.timezone`), `time_format` (assente = non scritto; `h24`\|`h12`), `ringtone` (`default` = non scritta; `ring1`…`ring5`) |
  | migrazione | tenant versione 14: indice `{"extra_lines.extension": 1}` su `phones` (down: toglie l'indice e cancella `phone_key_templates`) |
  | ACL | modulo `Phones` del pezzo 1, seed invariato (versione 7) |
  | audit | `phone.keys` (soggetto: MAC e `modello` o `propri`), `phone_template.set`, `phone_template.delete` (soggetto `yealink/T54W`) |
  | avvisi nuovi | `tasto_orfano`, `linea_senza_interno`, `modulo_non_montato`, `codice_coda_senza_code` |
  | prova | sezione `16p` di `packaging/test/in-container-test.sh`, dopo la 16o, su debian-12 e alpine-3.22 |

## Ordine e parallelismo (nota per l'esecutore)

- Il **Task 1** è il cancello: le sue risposte fissano catalogo (Task 2), chiavi dei generatori (Task 5-10) e la necessità di `subscribe_context` (Task 11).
- Il **Task 2** (catalogo e nomi) e poi il **Task 3** (tipi puri, `PhoneProfile`, stub dei generatori) vengono da soli, in quest'ordine.
- Dopo il Task 3, **in parallelo** in worktree separati:
  - **Task 4** (archivio MongoDB, migrazione, backup) — l'unico con testcontainers del gruppo;
  - **Task 5** (Yealink), **Task 6** (Snom), **Task 7** (Grandstream), **Task 8** (Fanvil), **Task 9** (Poly), **Task 10** (Gigaset) — puri, senza Mongo.
  Ognuno tocca solo il proprio file del generatore, il proprio file di test (`tests/provisioning_<produttore>.rs`) e i propri snapshot. `provisioning/mod.rs` e il dispatch li scrive il Task 3: gli altri non li modificano.
- Il **Task 11** (profilo condiviso e rotta pubblica) dopo i Task 4-10.
- Il **Task 12** (servizio, REST, audit) dopo l'11.
- Il **Task 13** (web) e il **Task 14** (TUI) dopo il 12, **in parallelo**. Il Task 13 scrive e committa per primo i testi condivisi (Step 1); il Task 14 parte da quel commit. Le loro suite Mongo girano una alla volta, sotto lucchetto.
- Il **Task 15** (prova end-to-end e documenti) alla fine.

## Review Focus

1. **Nomi ambigui** (`<mac>.cfg`, `<mac>.xml`): il file si serve solo nel formato del produttore del telefono in inventario, e solo se il produttore è fra i candidati del nome. Atteso: un MAC Gigaset su `<mac>.cfg` → 404; un MAC Yealink su `<mac>-yggdrasil.cfg` → 404; un Poly su `<mac>.cfg` → master senza password. Test nel Task 2 (`ambiguous_names_carry_their_candidates`) e nel Task 11 (`ambiguous_name_serves_the_inventory_vendor_only`).
2. **Pezzo 1 invariato:** il refactor `account` → `accounts` e i tasti non cambiano i file di un telefono senza linee in più, senza tasti e senza override. Atteso: gli snapshot del pezzo 1 identici. Test nel Task 3 (`piece1_snapshots_are_unchanged`, cioè la suite `provisioning_files` del pezzo 1 verde senza `.snap` modificati) e in ogni task dei generatori.
3. **Riferimenti orfani:** un BLF verso un interno cancellato, uno slot di un lotto ridotto, un tasto `line` su una linea non configurata, un tasto su un modulo non montato. Atteso: il file si genera senza quel tasto (posizione «nessuna funzione»), 200 e nessun 500, avviso nel dettaglio. Test nel Task 3 (`resolve_skips_orphans_with_warnings`) e nel Task 11 (`orphan_blf_is_skipped_not_500`).
4. **`PUT` parziale:** un `PUT /{slug}/phones/{mac}` o `PUT /{slug}/provisioning` senza i campi nuovi. Atteso: linee in più, moduli, override e impostazioni nuove restano quelli salvati. Test nel Task 12 (`put_without_new_fields_keeps_them`).
5. **`max_devices` con le linee in più:** lo stesso interno come linea 1 di un telefono e linea 2 di una base; la stessa base con l'interno due volte. Atteso: il conteggio conta entrambe le posizioni, il doppio sullo stesso telefono è 422, il superamento 409 con il testo del pezzo 1. Test nel Task 4 (`extra_lines_count_for_max_devices`).
6. **Etichette ostili** in ogni formato: virgolette, `<`, `&`, `\r\n`, `%`, `\u{202e}`, emoji, e un'etichetta che imita una chiave (`account.1.password = x`, `" reg.1.auth.password="x`). Atteso: nessuna riga o attributo in più, XML ben formato. Test in ogni task dei generatori (`hostile_labels_<produttore>`).
7. **Segreti nel `Debug`:** `PhoneProfile` con tre linee, `LineAccount`, `Extension`. Atteso: nessuna password in `{:?}` e `{:#?}`. Test nel Task 3.

---

### Task 1: Prove preliminari (cancello del piano)

**Files:**
- Create: `docs/progress/tasks/2026-12-05-prova-catalogo-tasti.md`
- Create: `crates/yggdrasil-telephony/tests/fixtures/provisioning/` (esempi registrati: `grandstream-grp2614.xml`, `grandstream-gxp2170.xml`, `grandstream-common.xml`, `fanvil-x4u.cfg`, `poly-master.cfg`, `poly-vvx450.cfg`, `poly-edge-e450.cfg`, `gigaset-n870.xml`, `yealink-w70b.cfg`, `yealink-t54w-keys.cfg`, `snom-d785-keys.xml`)
- Create: `crates/yggdrasil-telephony/tests/blf_context.rs`

Domande, ognuna con l'evidenza (fonte, comando e output) nel documento. Dove la documentazione tace, la risposta è **[ASSUNZIONE]**; i fixture sono composti a mano dalla documentazione e il commento in testa a ogni file lo dice (come nel pezzo 1).
1. **Grandstream** (GRP26xx e GXP16xx/21xx, dai template di configurazione ufficiali e dalla «SIP Device Provisioning Guide»): ordine delle richieste (`cfg<mac>.xml`, `cfg<modello>.xml`, `cfg.xml`, `cfg<mac>`); maiuscole o minuscole nel MAC e nel modello; P-value di account 1…N (attivo, nome, server, utente, autenticazione, password, nome visualizzato, trasporto), del provisioning (protocollo, percorso, controllo periodico), di fuso, lingua, formato dell'ora e suoneria; P-value dei tasti VPK (GRP) e MPK/VPK (GXP) con i codici di modalità di linea, BLF, chiamata rapida e «nessuna»; tasti dei moduli GBX20 e GXP2200EXT. Decidere P-value o alias (spec §18).
2. **Fanvil X-U**: formato accettato dal firmware corrente (testo `<<VOIP CONFIG FILE>>` o XML), nome del file con MAC (maiuscolo o minuscolo), file comune se esiste, chiavi delle linee, del provisioning, di fuso, lingua, formato dell'ora, suoneria e DSS (tipi e formato del valore BLF).
3. **Poly VVX ed Edge E**: ordine delle richieste, formato del master e di `CONFIG_FILES`, parametri `reg.N.*`, `prov.polling.*`, `device.prov.serverName` (riavvia il telefono?), `lineKey.N.*`, `attendant.resourceList.*`, il meccanismo più semplice per le chiamate rapide, fuso, lingua, formato dell'ora e suoneria; differenze fra VVX ed Edge E.
4. **Gigaset N610/N670/N870**: nome del file e maiuscole del MAC, `provisioning.xml`, `productID` di ogni base, parametri di account, assegnazione dell'account N al portatile N, provisioning periodico, fuso e lingua. Se l'assegnazione ai portatili non si trova: scriverlo nei vincoli con il ripiego della spec §8.3.
5. **Yealink W-series**: codici dei file comuni W60B, W70B, W80B; parametri `handset.N.*` su W70B e W80B.
6. **Tasti Yealink e Snom fissi**: `linekey.N.*` ed `expansion_module.M.key.N.*` (tipi 0, 13, 15, 16); `fkey`, `fkey_label` e numerazione dei moduli D7; formato dell'ora (`local_time.time_format`, `time_24_format`) e suoneria (`phone_setting.ring_type`, `user_ringer`).
7. **Catalogo**: linee, tasti (pagine comprese) e moduli di espansione di ogni modello della tabella §7.1 dalle schede tecniche; User-Agent dei produttori nuovi.
8. **Fusi e lingue** dei produttori nuovi per la tabella IANA del pezzo 1 (almeno `Europe/Rome`, `Europe/London`, `UTC`) e per `it`/`en`; suonerie 1-5.
9. **BLF:** dal generatore di `config_gen`, il `context` di un endpoint con classe di servizio, di una postazione e di un interno senza classe include (direttamente o per `include`) il context interno con gli `hint` degli interni e degli slot?

- [x] **Step 1: Scrivere `blf_context.rs`** (puro, sui generatori di `config_gen` con un tenant di prova: interno 101 con classe, 102 senza classe, postazione 103, lotto con slot 7161): per ognuno dei tre endpoint, risale le righe `include =>` di `extensions.conf` dal suo `context` e verifica che si arrivi al context che contiene `exten => 101,hint,` e `exten => 7161,hint,`. Test `endpoint_contexts_reach_the_hints`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test blf_context`. Se passa: nessun `subscribe_context`. Se fallisce: annotare nei vincoli che il Task 11 aggiunge `subscribe_context = <context interno>` agli endpoint e capovolge il test.
- [x] **Step 3: Rispondere alle domande 1-8** nel documento, con i fixture e la tabella del catalogo corretta.
- [x] **Step 4: Se una risposta contraddice la spec o questo piano**, scriverlo in fondo al documento sotto «Vincoli per i task successivi», con la correzione proposta e il task che la applica.
- [x] **Step 5: Commit** `test: prove preliminari del catalogo e dei tasti`.

### Task 2: Catalogo dei modelli e nomi dei file

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/catalog.rs`, `crates/yggdrasil-telephony/src/provisioning/mod.rs` (ri-esportazioni), `crates/yggdrasil-server/src/provisioning/http.rs` (adattamento a `RequestedFile` nuovo), `crates/yggdrasil-server/src/services/phones.rs` (suggerimenti degli sconosciuti), `crates/yggdrasil-ui/src/phones.rs` (`VENDORS` e copia dei modelli: aggiornata qui, tolta nel Task 13)
- Test: unitari in `catalog.rs`, `crates/yggdrasil-server/tests/ui_phones.rs` (`catalog_copy_matches_the_domain` resta verde fino al Task 13)

**Interfaces:**
- Consumes: Task 1 (catalogo corretto, nomi dei file, User-Agent).
- Produces (in `yggdrasil_telephony::provisioning`):
  - `enum Vendor { Yealink, Snom, Grandstream, Fanvil, Poly, Gigaset }` (serde minuscolo).
  - `enum DeviceKind { Desk, DectBase }` (serde `desk`, `dect_base`).
  - `struct ExpansionInfo { name: &'static str, keys: u16, max_modules: u8 }`.
  - `struct ModelInfo { vendor, model, family, kind: DeviceKind, lines: u8, keys: u16, expansion: Option<&'static ExpansionInfo>, common_file: Option<&'static str> }`.
  - `MODELS` con la tabella del Task 1; `fn models_of(vendor) -> impl Iterator<Item = &'static ModelInfo>`.
  - `enum FilePart { Main, PolyPhone }` e `enum RequestedFile { MacFile { candidates: &'static [Vendor], part: FilePart, mac: Mac }, Common { model: &'static ModelInfo } }`.
  - `parse_file_name`: `<mac>.cfg` → `[Yealink, Fanvil, Poly]`/`Main`; `<mac>.xml` → `[Snom, Gigaset]`/`Main`; `snom<modello>-<MAC>.htm` → `[Snom]`; `cfg<mac>.xml` → `[Grandstream]`; `<mac>-yggdrasil.cfg` → `[Poly]`/`PolyPhone`; comuni dal catalogo (`cfg<modello>.xml` senza distinzione di maiuscole; `000000000000.cfg` → un modello Poly qualunque). `cfg<mac>`, `cfg.xml`, `provisioning.xml` → `None`.
  - `fn vendor_hint(name: &str) -> Option<Vendor>` per la scheda «Sconosciuti» (un solo candidato → quel produttore; più candidati → `None`, salvo che lo User-Agent decida).
  - `model_from_user_agent` riconosce anche i produttori nuovi (formati del Task 1).
- Adattamento del server: in `http.rs` il controllo `phone.vendor != vendor` diventa `!candidates.contains(&phone.vendor)`; `FilePart::PolyPhone` per un telefono non Poly → 404 (il file vero arriva nel Task 11; fino ad allora `PolyPhone` risponde 404 anche ai Poly).

- [x] **Step 1: Scrivere i test falliti** (unitari in `catalog.rs`):
  - `ambiguous_names_carry_their_candidates` (`805EC0AA1601.cfg` → `[Yealink, Fanvil, Poly]`; `000413aa1602.xml` → `[Snom, Gigaset]`);
  - `grandstream_and_poly_names` (`cfg000b82aa1611.xml`, `CFG000B82AA1611.XML`, `64167faa1613-yggdrasil.cfg` → `PolyPhone`, `cfggrp2614.xml` e `cfgGRP2614.xml` → comune GRP2614, `000000000000.cfg` → comune Poly);
  - `ignored_vendor_names_are_none` (`cfg000b82aa1611`, `cfg.xml`, `provisioning.xml`, `64167faa1613-phone.cfg`, `64167faa1613-app.log`);
  - `catalog_matches_task1_table` (numero di modelli per produttore, linee, tasti, espansione e `kind` della tabella del Task 1; ogni `dect_base` ha `keys == 0` ed `expansion == None`);
  - `common_files_are_unique_per_vendor_family` (un nome comune non appartiene a due produttori);
  - `user_agent_suggests_new_vendors` (stringhe del Task 1);
  - i test del pezzo 1 in `catalog.rs` restano verdi (aggiornare solo la forma di `RequestedFile` nelle asserzioni).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib provisioning`. Atteso: FAIL.
- [x] **Step 3: Implementare** catalogo e nomi; adattare `http.rs`, `services/phones.rs` e la copia di `yggdrasil-ui/src/phones.rs` perché il workspace compili.
- [x] **Step 4: Eseguire** lo Step 2, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_files` (snapshot del pezzo 1 invariati) e sotto lucchetto `… -p yggdrasil-server --test provisioning_http`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: catalogo dei modelli con linee, tasti e produttori nuovi`.

### Task 3: Tipi dei tasti, delle linee e delle impostazioni; profilo a più linee

**Files:**
- Create: `crates/yggdrasil-telephony/src/provisioning/keys.rs`, `crates/yggdrasil-telephony/src/provisioning/settings.rs`, `crates/yggdrasil-telephony/src/provisioning/grandstream.rs`, `fanvil.rs`, `poly.rs`, `gigaset.rs` (stub)
- Modify: `crates/yggdrasil-telephony/src/provisioning/model.rs` (`Phone`, `PhoneInput`, `ProvisioningSettings`, `SettingsInput`, `PhoneProfile`, `LineAccount`), `crates/yggdrasil-telephony/src/provisioning/mod.rs` (dispatch, `preview`, ri-esportazioni), `crates/yggdrasil-telephony/src/provisioning/yealink.rs` e `snom.rs` (solo `accounts[0]` al posto di `account`), `crates/yggdrasil-telephony/src/extension.rs` (`Debug` a mano su `Extension`), `crates/yggdrasil-server/src/provisioning/http.rs` e `crates/yggdrasil-server/src/services/phones.rs` (costruzione del profilo con `accounts`, nessuna logica nuova)
- Test: unitari in `keys.rs`, `settings.rs`, `model.rs`; `crates/yggdrasil-telephony/tests/provisioning_files.rs` (snapshot del pezzo 1 invariati); `crates/yggdrasil-telephony/tests/extension.rs` (`extension_debug_hides_secrets`)

**Interfaces:**
- Consumes: Task 2 (`ModelInfo`, `DeviceKind`, `Vendor`).
- Produces (in `yggdrasil_telephony::provisioning`):
  - `keys.rs`:
    - `enum ServiceCode { HotdeskLogin, HotdeskLogout, QueueToggle, QueuePause, Voicemail }` con `fn code(self) -> &'static str` (`*11`, `*12`, `*45`, `*46`, `*97`) e `fn default_label(self) -> &'static str`;
    - `enum KeyKind { Line { line: u8 }, Blf { extension: String }, Park { slot: u32 }, SpeedDial { number: String }, Service { code: ServiceCode } }` (`#[serde(tag = "type", rename_all = "snake_case")]`);
    - `struct Key { module: u8, index: u16, kind: KeyKind, #[serde(default)] label: Option<String> }`;
    - `struct KeyContext { extensions: HashMap<String, String> /* numero → nome */, park_slots: HashSet<u32>, has_queues: bool }`;
    - `fn validate_keys(model: &ModelInfo, modules: u8, keys: &[Key], ctx: &KeyContext) -> Result<Vec<Key>, Vec<KeyError>>` (posizioni nei limiti, niente doppioni, linea del modello, interno e slot esistenti, numero `^[0-9*#+]{1,32}$`, etichetta pulita: vuota → `None`; `modules` = `max_modules` per il modello del tenant) con `struct KeyError { module: u8, index: u16, message: String }` (messaggi in italiano);
    - `enum KeyAction { Line { line: u8 }, Blf { number: String }, SpeedDial { number: String } }`; `struct ResolvedKey { module: u8, index: u16, action: KeyAction, label: String }`;
    - `enum KeyWarning { Orphan { module, index, reason: String }, LineWithoutExtension { index, line }, ModuleNotMounted { module }, QueueCodeWithoutQueues { index } }` (serde `tasto_orfano`, `linea_senza_interno`, `modulo_non_montato`, `codice_coda_senza_code`);
    - `fn resolve_keys(model: &ModelInfo, modules: u8, keys: &[Key], lines: &[u8], ctx: &KeyContext) -> (Vec<ResolvedKey>, Vec<KeyWarning>)` (pura; ordinata per `module`, `index`; scarta gli orfani con un avviso).
  - `settings.rs`:
    - `enum TimeFormat { H24, H12 }`; `enum Ringtone { Default, Ring1, Ring2, Ring3, Ring4, Ring5 }` (`Default` predefinito);
    - `struct PhoneOverrides { language: Option<ProvLanguage>, timezone: Option<String>, time_format: Option<TimeFormat>, ringtone: Option<Ringtone> }` (`Default`, tutti i campi `#[serde(default)]`);
    - `struct EffectiveSettings { language: ProvLanguage, timezone: String, time_format: Option<TimeFormat>, ringtone: Ringtone }`; `fn effective_settings(tenant_tz: &str, prov: &ProvisioningSettings, overrides: &PhoneOverrides) -> EffectiveSettings` (override → tenant → predefinito; fuso: override → `prov.timezone` → `tenant_tz`); validazione del fuso IANA con `jiff`.
  - `model.rs`:
    - `struct ExtraLine { line: u8, extension: String }`;
    - `Phone` con `#[serde(default)] extra_lines: Vec<ExtraLine>`, `#[serde(default)] expansion_modules: u8`, `#[serde(default)] overrides: PhoneOverrides`, `#[serde(default)] keys: Option<Vec<Key>>`;
    - `PhoneInput` con `extra_lines: Option<Vec<ExtraLine>>`, `expansion_modules: Option<u8>`, `overrides: Option<PhoneOverrides>` (assente = tiene il salvato) e `validate(&self, model) ` che controlla linee (2…`lines`, niente doppioni, diverse dalla linea 1) e moduli; `fn merge_into(&self, saved: Option<&Phone>) -> …` per il `PUT` parziale;
    - `ProvisioningSettings` e `SettingsInput` con `timezone: Option<String>`, `time_format: Option<TimeFormat>`, `ringtone: Ringtone` (`#[serde(default)]`; in `SettingsInput` i tre campi `Option` con «assente = tiene il salvato»); `Debug` a mano già presente su `ProvisioningSettings`: aggiungere i campi;
    - `struct LineAccount { line: u8, account: Account, transport: Transport }` con `Debug` a mano;
    - `PhoneProfile { mac, model, accounts: Vec<LineAccount>, sip_host, sip_port, provisioning_url, settings: EffectiveSettings, resync_min, keys: Option<Vec<ResolvedKey>>, expansion_modules: u8 }` (il `transport` passa nelle linee; `timezone` e `language` in `settings`); `Debug` a mano: password di ogni linea `********`, URL con `mask_url`.
    - `CommonProfile` con `settings: EffectiveSettings` al posto di `timezone`/`language`.
  - `mod.rs`: `generate` e `generate_common` con un ramo per produttore; `fn generate_secondary(profile) -> Option<GeneratedFile>` (solo Poly: il file `-yggdrasil.cfg`; `None` per gli altri); `preview` maschera la password di **ogni** linea e, per Poly, genera il file secondario.
  - Stub `grandstream.rs`, `fanvil.rs`, `poly.rs`, `gigaset.rs`: `pub fn mac_file(&PhoneProfile) -> GeneratedFile` e `pub fn common_file(&'static ModelInfo, &CommonProfile) -> GeneratedFile` che restituiscono un corpo vuoto con il `Content-Type` del formato; `poly::phone_file` idem. I Task 7-10 li riempiono.
  - `Extension`: `#[derive(Debug)]` tolto, `Debug` a mano con `sip_password: "********"` e `pin_hash` omesso.

- [x] **Step 1: Scrivere i test falliti:**
  - `keys.rs`: `validate_rejects_out_of_range_and_duplicates`, `validate_checks_extensions_slots_and_numbers` (BLF a 999 inesistente, slot 7170 fuori lotto, `06-123`, `+390612345678` valido), `labels_are_cleaned_and_capped_at_20`, `dect_base_has_no_keys`, `template_validation_uses_max_modules`, `resolve_skips_orphans_with_warnings` (interno sparito, slot sparito, linea 3 non configurata, modulo 2 non montato, `*45` senza code: avviso ma tasto tenuto), `resolve_maps_park_to_blf_and_service_to_speed_dial`, `default_labels`;
  - `settings.rs`: `override_beats_tenant_beats_default`, `phone_timezone_falls_back_to_tenant_timezone`, `invalid_timezone_is_rejected`;
  - `model.rs`: `extra_lines_validation` (linea 1, linea oltre il modello, doppione, stesso interno della linea 1), `put_merge_keeps_absent_fields`, `old_phone_documents_still_deserialize` (BSON del pezzo 1 senza i campi nuovi), `profile_debug_hides_secrets` (tre linee), `line_account_debug_hides_secrets`, `settings_debug_hides_token` (con i campi nuovi);
  - `extension.rs`: `extension_debug_hides_secrets`;
  - la suite `provisioning_files` del pezzo 1 resta verde **senza** toccare gli snapshot (`piece1_snapshots_are_unchanged`).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib provisioning`. Atteso: FAIL.
- [x] **Step 3: Implementare** tipi, funzioni, stub e dispatch; adattare `yealink.rs` e `snom.rs` a `accounts.first()` e `settings` senza cambiare l'uscita; adattare la costruzione del profilo nel server (una sola linea, nessun tasto: il resto arriva nel Task 11).
- [x] **Step 4: Eseguire** lo Step 2, poi `… -p yggdrasil-telephony --test provisioning_files`, `… --test extension` (sotto lucchetto), e sotto lucchetto `… -p yggdrasil-server --test provisioning_http`. Atteso: PASS e `git status` senza `.snap` modificati.
- [x] **Step 5: Commit** `feat: tasti, linee e impostazioni dei telefoni nel dominio`.

### Task 4: Archivio — linee in più, tasti, modelli dei tasti, migrazione 14 e backup (parallelo ai Task 5-10)

**Files:**
- Create: `crates/yggdrasil-telephony/src/provisioning/templates.rs`
- Modify: `crates/yggdrasil-telephony/src/provisioning/store.rs`, `crates/yggdrasil-telephony/src/provisioning/mod.rs` (solo `pub mod templates;` e ri-esportazioni: unica riga condivisa, i Task 5-10 non toccano `mod.rs`), `crates/yggdrasil-telephony/src/extension.rs` (`delete_extension` e `set_extension_options` con le linee in più), `crates/yggdrasil-telephony/src/migrations.rs` (versione 14), `crates/yggdrasil-server/src/backup/catalog.rs`
- Test: `crates/yggdrasil-telephony/tests/provisioning_store.rs` (Mongo), `crates/yggdrasil-server/tests/backup_mongo.rs`

**Interfaces:**
- Consumes: Task 3 (tipi).
- Produces:
  - `store.rs`: `create_phone` e `update_phone` con linee in più (conteggio per `max_devices` con `$or: [{extension}, {"extra_lines.extension"}]`, escluso il telefono stesso in `update`; interno inesistente → `NotFound`; cambio di modello rifiutato se linee, moduli o tasti propri non ci stanno, `InvalidValue` con l'elenco); `phones_of_extension` include le linee in più (quindi `Ref::Phone` e il limite le vedono senza altro codice); `async fn set_phone_keys(db, mac, keys: Option<Vec<Key>>) -> Result<Phone, TelephonyError>` (`None` = `inherit`).
  - `save_settings` con i campi nuovi e la regola «assente = tiene il salvato».
  - `templates.rs`: `PHONE_KEY_TEMPLATES_COLLECTION = "phone_key_templates"`; `struct KeyTemplate { #[serde(rename = "_id")] id: String /* "yealink/T54W" */, keys: Vec<Key>, updated_at: DateTime }`; `fn template_id(vendor, model) -> String`; `async fn get_template(db, vendor, model) -> Result<Option<KeyTemplate>, _>`, `list_templates(db)`, `put_template(db, model: &ModelInfo, keys: Vec<Key>, now) -> Result<KeyTemplate, _>` (rifiuta `dect_base`), `delete_template(db, vendor, model) -> Result<bool, _>`; `async fn key_context(db) -> Result<KeyContext, TelephonyError>` (interni con nome, slot di tutti i lotti, presenza di code).
  - Migrazione 14 dei Valori; backup: `"phone_key_templates"` in `TENANT_INCLUDED`.

- [x] **Step 1: Scrivere i test falliti** (`provisioning_store.rs`, Mongo):
  - `extra_lines_count_for_max_devices` (101 con `max_devices = 2`: linea 1 di un T54W e linea 2 di un W70B ok; terza posizione → `Conflict` con `full_message("101", 2, 2)`);
  - `same_extension_twice_on_one_phone_is_invalid`;
  - `extension_on_extra_line_cannot_be_deleted` (`InUse(["phone …"])`); `lowering_max_devices_counts_extra_lines`;
  - `model_change_that_does_not_fit_is_refused` (W70B con linea 5 → W60B ok; T54W con tasto 27 → T31G rifiutato);
  - `set_keys_inherit_and_custom_round_trip`;
  - `templates_crud_and_dect_refused`;
  - `key_context_lists_extensions_slots_and_queues`;
  - `settings_new_fields_round_trip_and_absent_keeps_saved`;
  - `migration_14_up_and_down`;
  - `backup_mongo.rs`: `every_collection_is_classified_exactly_once` verde con la collezione nuova.
- [x] **Step 2: Eseguire**, uno alla volta e sotto lucchetto, `… -p yggdrasil-telephony --test provisioning_store` e `… -p yggdrasil-server --test backup_mongo`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** le due suite dello Step 2, poi sotto lucchetto `… -p yggdrasil-telephony --test extension`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: archivio delle linee in più e dei modelli dei tasti`.

### Task 5: Generatore Yealink — linee, tasti, moduli, DECT W-series, ora e suoneria (parallelo)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/yealink.rs`
- Create: `crates/yggdrasil-telephony/tests/provisioning_yealink.rs`, snapshot in `crates/yggdrasil-telephony/tests/snapshots/`

**Interfaces:**
- Consumes: Task 3 (`PhoneProfile`, `ResolvedKey`, `EffectiveSettings`), Task 1 (chiavi, codici W, fixture `yealink-t54w-keys.cfg` e `yealink-w70b.cfg`).
- Produces: `yealink::mac_file` e `yealink::common_file` con:
  - `account.N.*` per ogni `LineAccount` (schema della linea 1 del pezzo 1);
  - con `keys: Some(_)`: `linekey.N.type/value/label/line` per **tutte** le posizioni `1..=model.keys` (tipo 0 dove non c'è tasto) e `expansion_module.M.key.N.*` per i moduli montati; tipi 15 linea, 16 BLF, 13 chiamata rapida (valori del Task 1);
  - DECT (`kind == DectBase`): `handset.N.incoming_lines`, `dial_out_lines`, `dial_out_default_line`, `name` per ogni linea; nessun tasto e nessuna suoneria;
  - `time_format` e `ringtone` solo se impostati (spec §8.4).

- [x] **Step 1: Scrivere i test falliti:** snapshot `yealink_t54w_three_lines`, `yealink_t54w_keys`, `yealink_t54w_keys_with_exp50`, `yealink_w70b_two_handsets`, `yealink_settings_h12_ring2`; `hostile_labels_yealink` (Review Focus 6: nessuna riga in più, nessuna chiave iniettata); `managed_keys_write_every_position` (27 righe `linekey.N.type` per il T54W); `unmanaged_keys_write_none`; `dect_has_handsets_and_no_keys`; `matches_task1_examples`; `piece1_output_unchanged` (profilo a una linea senza tasti né impostazioni: uguale al file del pezzo 1).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_yealink`. Atteso: FAIL.
- [x] **Step 3: Implementare.** Accettare i nuovi snapshot con `cargo insta review` solo dopo averli letti; nessun `.snap` del pezzo 1 cambia.
- [x] **Step 4: Eseguire** lo Step 2 e `… --test provisioning_files`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: tasti, linee e DECT nel generatore Yealink`.

### Task 6: Generatore Snom — linee, tasti, moduli D7, ora e suoneria (parallelo)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/snom.rs`
- Create: `crates/yggdrasil-telephony/tests/provisioning_snom.rs`, snapshot

**Interfaces:**
- Consumes: Task 3, Task 1 (fkey, numerazione D7, `time_24_format`, `user_ringer`, fixture `snom-d785-keys.xml`).
- Produces: `snom::mac_file` con `user_*` per ogni linea (`idx` = linea); con tasti gestiti, `<fkey idx="…">` per tutte le posizioni (vuote dove non c'è tasto) con `line`, `blf <sip:NUMERO@HOST>` e `speed NUMERO`, ed etichette secondo il Task 1; `time_24_format` e `user_ringer` solo se impostati.

- [x] **Step 1: Scrivere i test falliti:** snapshot `snom_d785_three_lines`, `snom_d785_keys`, `snom_d785_keys_with_d7`, `snom_settings_h12_ring2`; `hostile_labels_snom` (XML ben formato con `quick_xml::Reader`, etichetta riletta uguale a quella pulita); `managed_keys_write_every_position`; `blf_uses_the_sip_host`; `matches_task1_examples`; `piece1_output_unchanged`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_snom`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2 e `… --test provisioning_files`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: tasti e linee nel generatore Snom`.

### Task 7: Generatore Grandstream (parallelo)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/grandstream.rs`
- Create: `crates/yggdrasil-telephony/tests/provisioning_grandstream.rs`, snapshot

**Interfaces:**
- Consumes: Task 3, Task 1 (P-value di account, provisioning, fuso, lingua, ora, suoneria, VPK/MPK, moduli; fixture `grandstream-*.xml`).
- Produces: `grandstream::mac_file` (`application/xml; charset=utf-8`): `<?xml …?><gs_provision version="1"><mac>…</mac><config version="1">` con un elemento per P-value; account 1…N con i blocchi del Task 1; provisioning (`P212` HTTPS, `P237` URL, `P194`/`P193`); impostazioni; tasti con i P-value della famiglia (GRP o GXP, scelti da `model.family`) per tutte le posizioni quando gestiti. `grandstream::common_file`: provisioning e impostazioni, senza `<mac>` e senza account. Valori con `xml_escape` dopo la pulizia dei caratteri di controllo.

- [x] Step 1: Scrivere i test falliti: snapshot grandstream_grp2614_one_line, grandstream_grp2614_two_lines_keys, grandstream_gxp2170_keys_with_gxp2200ext, grandstream_without_account, grandstream_common_grp2614; hostile_labels_grandstream; transport_values (0 UDP, 1 TCP); common_file_has_no_secrets; file_contains_only_its_extensions; provisioning_url_and_resync; matches_task1_examples; grp_and_gxp_use_their_mode_codes (Task 1, vincolo 3).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_grandstream`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2. Atteso: PASS.
- [x] **Step 5: Commit** `feat: generatore dei file Grandstream`.

### Task 8: Generatore Fanvil (parallelo)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/fanvil.rs`
- Create: `crates/yggdrasil-telephony/tests/provisioning_fanvil.rs`, snapshot

**Interfaces:**
- Consumes: Task 3, Task 1 (formato scelto, chiavi, DSS, fixture `fanvil-x4u.cfg`).
- Produces: `fanvil::mac_file` (`text/plain; charset=utf-8`) nel formato del Task 1 (spec §8.3): sezioni, una riga per impostazione, linee 1…N, provisioning, impostazioni, tasti DSS per tutte le posizioni quando gestiti; `fn fanvil_value(&str) -> String` (via `\r`, `\n` e i caratteri di controllo, al massimo 99 caratteri). `common_file` solo se il Task 1 ne ha trovato uno; altrimenti `generate_common` non è mai chiamato per Fanvil (il catalogo ha `common_file: None`).

- [x] **Step 1: Scrivere i test falliti:** snapshot `fanvil_x4u_one_line`, `fanvil_x4u_two_lines_keys`, `fanvil_without_account`; `hostile_labels_fanvil` (nessuna riga in più, nessuna sezione `<…>` iniettata); `transport_values`; `file_contains_only_its_extensions`; `provisioning_url_and_resync`; `matches_task1_examples`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_fanvil`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2. Atteso: PASS.
- [x] **Step 5: Commit** `feat: generatore dei file Fanvil`.

### Task 9: Generatore Poly — master e file del telefono (parallelo)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/poly.rs`
- Create: `crates/yggdrasil-telephony/tests/provisioning_poly.rs`, snapshot

**Interfaces:**
- Consumes: Task 3, Task 1 (master, `reg.*`, `prov.*`, `device.*`, `lineKey.*`, `attendant.*`, chiamate rapide; fixture `poly-*.cfg`).
- Produces:
  - `poly::master_file() -> GeneratedFile` (usato da `mac_file` e da `common_file`): `<?xml …?><APPLICATION APP_FILE_PATH="" CONFIG_FILES="[PHONE_MAC_ADDRESS]-yggdrasil.cfg" …/>`, nessun dato del tenant;
  - `poly::phone_file(&PhoneProfile) -> GeneratedFile` (`application/xml; charset=utf-8`): `<polycomConfig>` con attributi `reg.N.*` per ogni linea, provisioning, impostazioni e, con tasti gestiti, `lineKey.reassignment.enabled="1"`, `lineKey.N.category`/`index` per tutte le posizioni, `attendant.resourceList.K.*` per i BLF e il meccanismo del Task 1 per le chiamate rapide. Attributi con `xml_escape` dopo la pulizia.
  - `generate_secondary` (Task 3) chiama `poly::phone_file` per i Poly.

- [x] **Step 1: Scrivere i test falliti:** snapshot `poly_master`, `poly_vvx450_one_line`, `poly_vvx450_two_lines_keys`, `poly_edge_e450_keys`, `poly_without_account`; `master_has_no_secrets` (nessuna password, nessun `sip_username`, nessun nome di interno, nessun token); `hostile_labels_poly` (XML ben formato; un'etichetta `" reg.1.auth.password="x` non crea un attributo); `transport_values` (`UDPOnly`, `TCPOnly`); `blf_entries_follow_key_order`; `matches_task1_examples`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_poly`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2. Atteso: PASS.
- [x] **Step 5: Commit** `feat: generatore dei file Poly`.

### Task 10: Generatore Gigaset (parallelo)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/gigaset.rs`
- Create: `crates/yggdrasil-telephony/tests/provisioning_gigaset.rs`, snapshot

**Interfaces:**
- Consumes: Task 3, Task 1 (parametri, `productID`, assegnazione ai portatili o ripiego; fixture `gigaset-n870.xml`).
- Produces: `gigaset::mac_file` (`application/xml; charset=utf-8`): `<provisioning version="1.1" productID="…"><nvm>` con `<param name="…" value="…"/>` per ogni linea (e assegnazione al portatile N se il Task 1 l'ha trovata), provisioning, fuso, lingua, formato dell'ora se previsto. Nessun tasto, nessuna suoneria. `productID` dalla famiglia del modello.

- [x] **Step 1: Scrivere i test falliti:** snapshot `gigaset_n870_two_handsets`, `gigaset_n610_one_handset`, `gigaset_without_account`; `hostile_display_name_gigaset` (XML ben formato, attributi non iniettati); `transport_values`; `file_contains_only_its_extensions`; `ignores_keys_and_ringtone`; `matches_task1_examples`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_gigaset`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2. Atteso: PASS.
- [x] **Step 5: Commit** `feat: generatore dei file Gigaset`.

### Task 11: Profilo condiviso e rotta pubblica

**Files:**
- Create: `crates/yggdrasil-server/src/provisioning/profile.rs`
- Modify: `crates/yggdrasil-server/src/provisioning/mod.rs`, `crates/yggdrasil-server/src/provisioning/http.rs` (passi 9-10 di `decide`, `FilePart::PolyPhone`), `crates/yggdrasil-server/src/services/phones.rs` (`preview` usa `profile.rs`); solo se il Task 1 lo ha chiesto: `crates/yggdrasil-telephony/src/config_gen.rs` (`subscribe_context` negli endpoint) e `crates/yggdrasil-telephony/tests/blf_context.rs` (capovolto)
- Test: `crates/yggdrasil-server/tests/provisioning_http.rs` (Mongo)

**Interfaces:**
- Consumes: Task 2 (`RequestedFile`, `FilePart`), Task 3 (`resolve_keys`, `effective_settings`, `PhoneProfile`, `generate_secondary`, `preview`), Task 4 (`get_template`, `key_context`), Task 5-10 (generatori).
- Produces:
  - `profile.rs`: `pub struct BuiltProfile { pub profile: PhoneProfile, pub warnings: Vec<KeyWarning> }` (`Debug` a mano che delega a `PhoneProfile`); `pub async fn build_profile(db: &Database, phone: &Phone, model: &'static ModelInfo, sip_host: &str, url: String, prov: &ProvisioningSettings) -> Result<BuiltProfile, TelephonyError>`:
    - linee: linea 1 da `extension`, poi `extra_lines`; un interno che non c'è più → linea saltata (nessun account), come il pezzo 1;
    - tasti: `phone.keys` se `Some`, altrimenti il modello del tenant per `vendor/model`, altrimenti `None`; risolti con `key_context` e le linee configurate;
    - impostazioni con `effective_settings` (fuso del tenant da `get_settings`).
  - `http.rs`: il file con MAC si serve se `candidates` contiene `phone.vendor`; `FilePart::Main` per un Poly → master; `FilePart::PolyPhone` per un Poly → `generate_secondary`; ogni altra combinazione → 404 senza evento. `record_fetch` registra anche il file secondario Poly.
  - `services/phones.rs::preview` usa `build_profile`: le due copie del profilo spariscono.

- [x] **Step 1: Scrivere i test falliti** (`provisioning_http.rs`):
  - `ambiguous_name_serves_the_inventory_vendor_only` (Fanvil su `<mac>.cfg` → file Fanvil; Poly su `<mac>.cfg` → master senza password; Gigaset su `<mac>.cfg` → 404; Snom su `<MAC>.xml` → Snom; Gigaset su `<MAC>.xml` → Gigaset; nessun evento `prov_scan`);
  - `poly_phone_file_only_for_poly` (`<mac>-yggdrasil.cfg` per Poly → 200 con la password; per Yealink → 404);
  - `grandstream_mac_and_common_files`;
  - `extra_lines_are_in_the_file` (W70B con 195 e 196);
  - `template_keys_are_used_until_custom` (modello del tenant, poi `custom`, poi `inherit`);
  - `orphan_blf_is_skipped_not_500` (BLF verso un interno cancellato a mano nel DB);
  - `extension_of_extra_line_missing_is_skipped`;
  - `settings_inheritance_reaches_the_file` (`h12` del tenant, override `h24`);
  - `preview_masks_every_line_and_the_token` (servizio: tre linee, Poly mostra il file secondario);
  - `logs_never_contain_passwords_of_any_line` (come il test del pezzo 1, con tre linee e il file Poly secondario);
  - se il Task 1 l'ha chiesto: `endpoints_have_subscribe_context` in `config_gen`.
- [x] **Step 2: Eseguire** sotto lucchetto `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test provisioning_http`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto `… --test phones_api`, e (se `config_gen` è cambiato) `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test config_gen` e `… --test blf_context`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: profilo condiviso dei telefoni e file dei produttori nuovi`.

### Task 12: Servizio, REST e audit

**Files:**
- Modify: `crates/yggdrasil-server/src/services/phones.rs`, `crates/yggdrasil-server/src/provisioning/rest.rs`, `crates/yggdrasil-server/src/services/audit.rs` (azioni)
- Test: `crates/yggdrasil-server/tests/phones_api.rs` (Mongo)

**Interfaces:**
- Consumes: Task 4 (archivio e modelli), Task 11 (`build_profile`).
- Produces (`services::phones`, usato da REST, web e TUI):
  - `struct ModelRow { vendor: Vendor, model: String, kind: DeviceKind, lines: u8, keys: u16, expansion: Option<ExpansionRow { name, keys, max_modules }> }`; `fn models() -> Vec<ModelRow>`.
  - `PhoneDetail` in più: `extra_lines: Vec<ExtraLine>`, `expansion_modules: u8`, `overrides: PhoneOverrides`, `effective: EffectiveSettings`, `keys_source: KeysSource` (`template`, `custom`, `none`); `PhoneWarning` con le quattro voci nuove (con posizione e motivo nel JSON).
  - `struct PhoneKeysView { mode: KeysMode /* inherit | custom */, keys: Vec<Key>, effective: Vec<ResolvedKeyRow>, warnings: Vec<KeyWarning> }`; `async fn keys(state, tenant, mac) -> Result<PhoneKeysView, _>`; `async fn set_keys(state, tenant, user, mac, input: KeysInput { mode, keys: Option<Vec<Key>> }) -> Result<PhoneKeysView, _>` (validazione con `validate_keys` e 422 con gli errori per posizione; audit `phone.keys`).
  - `struct TemplateRow { vendor, model, keys: usize, phones: usize }`; `templates(state, tenant)`, `template(state, tenant, vendor, model) -> Result<Option<KeyTemplate>, _>`, `put_template(…, user, vendor, model, keys)`, `delete_template(…, user, vendor, model)` (audit `phone_template.set`/`.delete`).
  - `ProvisioningView` con `timezone`, `time_format`, `ringtone` (il `Debug` a mano già presente si allarga ai campi nuovi).
  - `create`/`update` con i campi nuovi e il `PUT` parziale (`PhoneInput::merge_into`).
  - REST del §10.1 della spec, ognuna con `RequiredPermission` e la sua `PermissionDeclaration`; `PUT /{slug}/phones/{mac}/keys` e i modelli con 422 per errori di validazione nella forma `{"errors": [{"module", "index", "message"}]}`.

- [x] **Step 1: Scrivere i test falliti** (`phones_api.rs`):
  - `models_endpoint_lists_the_catalog`;
  - `create_with_extra_lines_and_codes` (201; 409 interno pieno contando le linee; 422 linea oltre il modello; 422 tasti su DECT);
  - `put_without_new_fields_keeps_them` (Review Focus 4), anche per `PUT /{slug}/provisioning`;
  - `keys_inherit_custom_and_validation_errors_by_position`;
  - `templates_crud_permissions_and_dect_refused`;
  - `detail_shows_effective_settings_source_and_new_warnings`;
  - `audit_has_keys_and_template_actions_without_secrets`;
  - `permissions` (senza `Phones` 403 su ogni rotta nuova; `Lettura` legge tasti e modelli ma riceve 403 in scrittura);
  - `every_phone_route_declares_its_permission` (esteso alle rotte nuove).
- [x] **Step 2: Eseguire** sotto lucchetto `… -p yggdrasil-server --test phones_api`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto `… --test provisioning_http` e `… --test extensions`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: REST e audit dei tasti, dei modelli e delle impostazioni dei telefoni`.

### Task 13: Pannello web (parallelo al Task 14)

**Files:**
- Modify: `crates/yggdrasil-ui/src/phones.rs` (testi condivisi; la copia del catalogo `MODELS` sparisce), `crates/yggdrasil-ui/src/server/phones.rs` (tipi e server function per modelli, tasti e modelli dei tasti), `crates/yggdrasil-ui/src/pages/phones.rs` (scheda «Modelli dei tasti», scheda «Tasti», campi nuovi), `crates/yggdrasil-ui/src/pages/provisioning.rs` se contiene la scheda Impostazioni del tenant, `crates/yggdrasil-server/src/ui_phones.rs`, `crates/yggdrasil-server/src/ui_auth.rs` (`UI_PAGES`, `UI_SERVER_FNS`)
- Create: `crates/yggdrasil-ui/src/pages/phone_keys.rs` (editor dei tasti, componente unico)
- Test: `crates/yggdrasil-server/tests/ui_phones.rs` (Mongo), `crates/yggdrasil-server/tests/ui_routes_declared.rs`, `crates/yggdrasil-ui/tests/no_raw_controls.rs`

**Interfaces:**
- Consumes: Task 12 (servizio e tipi).
- Produces: in `yggdrasil_ui::phones` almeno `TAB_TEMPLATES = "Modelli dei tasti"`, `TAB_KEYS = "Tasti"`, `KEYS_INHERIT = "Come il modello del tenant"`, `KEYS_CUSTOM = "Tasti propri"`, `KEYS_COPY_TEMPLATE = "Personalizza partendo dal modello"`, `SHOW_ALL_POSITIONS = "Mostra tutte le posizioni"`, `KEY_KINDS: [(&str, &str); 5]` («Linea», «BLF interno», «Parcheggio», «Chiamata rapida», «Codice di servizio»), `SERVICE_CODES: [(&str, &str, &str); 5]` (valore, codice, etichetta), `TIME_FORMATS`, `RINGTONES`, `INHERIT_FROM_TENANT = "Come il tenant"`, `NOT_MANAGED = "Non gestito"`, `HANDSET = "Portatile"`, le etichette dei quattro avvisi nuovi, `fn position_label(module: u8, index: u16) -> String` («Tasto 5», «Modulo 1, tasto 12»), `fn validate_key_label(&str) -> Result<Option<String>, &'static str>`, `fn validate_speed_dial(&str) -> Result<String, &'static str>`.

- [x] **Step 1: Scrivere e committare per primi** i testi di `yggdrasil-ui/src/phones.rs` e i tipi di `server/phones.rs` (commit `feat: testi condivisi dei tasti dei telefoni`): il Task 14 parte da qui.
- [x] **Step 2: Scrivere i test falliti** (`ui_phones.rs`):
  - scheda «Modelli dei tasti» 200 per l'amministratore, 403 senza `Phones`, salvataggio con la stessa validazione della REST (errore sulla riga giusta);
  - scheda «Tasti» del telefono: `inherit`/`custom`, «Personalizza partendo dal modello» copia i tasti, avvisi visibili;
  - modifica del telefono con linee in più (per un W70B le righe si chiamano «Portatile N»), moduli e override; un `PUT` dalla pagina non perde i campi che la pagina non mostra;
  - scheda Impostazioni con fuso, formato dell'ora e suoneria;
  - l'HTML della pagina di un W70B non contiene le password delle due linee;
  - `models_come_from_the_server` (al posto di `catalog_copy_matches_the_domain`).
- [x] **Step 3: Eseguire** sotto lucchetto `… --test ui_phones`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test ui_routes_declared` e `… -p yggdrasil-ui --test no_raw_controls`. Atteso: FAIL.
- [x] **Step 4: Implementare** con Data Grid, Tabs, Select, Input, Radio Group, Dialog e Code Block di rust-ui (§12 della spec), toast Sonner per gli esiti, a tutta larghezza.
- [x] **Step 5: Eseguire i test.** Atteso: PASS. Screenshot chiaro e scuro a 1440 e a 390 della scheda «Modelli dei tasti», dell'editor con 27 posizioni, della scheda «Tasti» con gli avvisi e del form di un W70B; guardati, correggere quello che si taglia o esce dalla scheda.
- [x] **Step 6: Commit** `feat: tasti e modelli dei tasti nel pannello`.

### Task 14: TUI (parallelo al Task 13, dopo il suo Step 1)

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/phone_keys.rs`, `crates/yggdrasil-tui/tests/render_phone_keys.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs` (operazioni e nomi), `crates/yggdrasil-tui/src/ui/phones.rs` (campi nuovi del form, vista «Tasti», vista «Modelli dei tasti»), `crates/yggdrasil-tui/src/ui/provisioning.rs` (impostazioni nuove), `crates/yggdrasil-tui/src/ui/mod.rs`, `crates/yggdrasil-server/src/tui_channel/phones.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`
- Test: `crates/yggdrasil-tui/tests/render_phone_keys.rs`, `crates/yggdrasil-server/tests/tui_channel.rs`

**Interfaces:**
- Consumes: Task 12 (servizio), Task 13 Step 1 (`yggdrasil_ui::phones`).
- Produces: `Op::PhoneModels`, `PhoneKeysGet { mac }`, `PhoneKeysSet { mac, input }`, `PhoneTemplatesList`, `PhoneTemplateGet { vendor, model }`, `PhoneTemplateSet { vendor, model, keys }`, `PhoneTemplateDelete { vendor, model }`; nomi `phone_models`, `phone_keys_get`, `phone_keys_set`, `phone_templates_list`, `phone_template_get`, `phone_template_set`, `phone_template_delete` in `Op::name`. `PhoneCreate`/`PhoneUpdate` e `ProvisioningSet` portano i campi nuovi con `#[serde(default)]` (un client vecchio non azzera niente: assente = tiene il salvato). Ogni operazione passa da `require_tenant(&t, PHONES_…)` e usa `user.user_id` per l'audit.

- [x] **Step 1: Scrivere i test falliti:** render dell'elenco dei tasti effettivi con gli avvisi, del form di modifica di un tasto (tipo, valore, etichetta), del form di un W70B con «Portatile 2», delle impostazioni con formato dell'ora e suoneria; la cancellazione di un modello dei tasti chiede conferma; in `tui_channel.rs` ogni operazione nuova passa dal servizio con gli stessi permessi e messaggi della REST, e `phone_keys_get` dà il JSON che usa la prova.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-tui --test render_phone_keys`, poi sotto lucchetto `… -p yggdrasil-server --test tui_channel`. Atteso: FAIL.
- [x] **Step 3: Implementare** con i testi di `yggdrasil-ui/src/phones.rs`.
- [x] **Step 4: Eseguire i test,** più `… -p yggdrasil-tui --test render_phones`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: tasti e modelli dei tasti nella TUI`.
- [x] Fusione con il Task 13: la TUI usa la conversione dei tasti del pannello (errori per posizione), `MODELS` tolto, avviso se il catalogo non è letto
- [x] Correzioni della revisione del Task 13: I1 (errori della copia dal modello) e M2 (override parziali), con i test
- [x] Verifica: check, test per suite, clippy, fmt; 0 container

### Task 15: Prova end-to-end 16p e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16p` dopo la 16o), `packaging/test/sipp/run.sh` (sottocomando `sipp-subscribe`), `packaging/install-test.sh` (operazioni nuove di `recordings_js` se servono), `README.md` e `packaging/README.md` (produttori, tasti, DECT, nomi dei file, limiti), `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`
- Create: `packaging/test/sipp/subscribe.xml`

**Interfaces:**
- Consumes: tutto.
- Produces:
  - `subscribe.xml`: `SUBSCRIBE` con `Event: dialog`, `Accept: application/dialog-info+xml`, `Expires: 60`, risposta al `401` con digest, attesa di `200` e di un `NOTIFY` (risposto con `200`), poi `SUBSCRIBE` con `Expires: 0`.
  - `run.sh sipp-subscribe <nome> <utente> <password> <numero>`: esegue lo scenario dal container scelto verso `PBX_IP` e stampa il corpo del primo `NOTIFY`; codice d'uscita 0 se lo scenario è riuscito.
  - Riuso di `prov-ca`, `prov-get` e della configurazione `direct_tls` della 16o (con lo stesso ripristino finale).

- [x] **Step 1: Scrivere la sezione 16p** con la preparazione e i 18 casi del §16 della spec: interni `192`-`197`, lotto `p16p` con slot `7161`-`7163`, telefoni dei sei produttori; registrazioni SIPp con le credenziali estratte dai file Grandstream, Fanvil e dalla linea 2 del W70B; `SUBSCRIBE` per `191` e `7161`; controlli XML con `python3 -c 'import xml.etree.ElementTree'` sui file Grandstream, Poly e Gigaset.
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0, 16o e 16p verdi.
- [x] **Step 4: Lo stesso su `alpine-3.22`.** Atteso: exit 0, 16o e 16p verdi.
- [x] **Step 5: Eseguire i test per crate, uno alla volta, più clippy e fmt.** Atteso: 0 falliti, nessun container rimasto, nessun `.snap` del pezzo 1 modificato.
- [x] **Step 6: Aggiornare README, `packaging/README.md`, roadmap, JOURNAL e STATE** con esiti, numero di verifiche per sistema, limiti reali (nessun telefono fisico: prova a mano dei tasti e del DECT nel report del mattino; parti **[ASSUNZIONE]** del Task 1 ancora da confermare su hardware) e i Ruling di questo piano.
- [x] **Step 7: Commit** `test: prova end-to-end del catalogo e dei tasti`.
- [x] Revisione finale I1: prova BLF a due tenant (blf_context.rs)
- [x] Revisione finale I2: «Personalizza partendo dal modello» copia solo i tasti risolti (ui_phones.rs, TUI p)
- [x] Revisione finale m-UI1: scelta dei tasti con RadioGroup + Field di rust-ui (phone_keys.rs)
- [x] Revisione finale: suite, clippy, fmt e rapporto final-fix-report.md

---

## Ruling del piano

1. Ruling: il Task 3 crea gli stub dei quattro generatori nuovi (corpo vuoto) e il dispatch in `mod.rs`, e i Task 5-10 toccano solo il proprio file — così sei generatori si costruiscono in parallelo senza conflitti su `mod.rs` — costo: fra il Task 3 e il Task 11 il branch servirebbe file vuoti ai produttori nuovi, ma il branch non va in `develop` prima della fine.
2. Ruling: una suite di test e una cartella di snapshot per produttore (`tests/provisioning_<produttore>.rs`) invece di allargare `provisioning_files.rs` — i task paralleli non toccano lo stesso file e gli snapshot del pezzo 1 restano in una suite che nessuno modifica — costo: sei file di test in più.
3. Ruling: la costruzione del profilo si sposta in `provisioning/profile.rs` del server, usata da rotta pubblica e anteprima — oggi è copiata in due punti e con linee, tasti e impostazioni le copie divergerebbero — costo: un modulo in più.
4. Ruling: `RequestedFile::MacFile` porta l'insieme dei produttori candidati e la parte del file (`Main`, `PolyPhone`) — è la forma minima per i nomi ambigui e per il file secondario Poly — costo: il ramo del server diventa un `contains`.
5. Ruling: la verifica del BLF nel Task 1 è un test puro sui context generati, non una prova su Asterisk — un test di unità basta a decidere se serve `subscribe_context`, e la 16p prova il `SUBSCRIBE` vero — costo: se Asterisk risolve gli hint diversamente dalle regole di `include`, lo scopre la 16p e il Task 11 va riaperto.
6. Ruling: il catalogo della UI resta una copia fino al Task 13, poi arriva dal server — così il workspace compila a ogni task — costo: la copia va allargata una volta nel Task 2 e buttata nel Task 13.
7. Ruling: il `PUT` parziale si implementa con campi `Option` in `PhoneInput` e `SettingsInput` e una funzione `merge_into` nel dominio, testata lì — la regola vale per REST, web e TUI allo stesso modo — costo: un tipo d'ingresso un po' più verboso.
8. Ruling: la 16p riusa la configurazione `direct_tls`, la CA e i sottocomandi della 16o invece di rifarli — meno tempo di prova e un solo ripristino della configurazione — costo: la 16p dipende dalla 16o; se si vuole eseguirla da sola va estratta una funzione di preparazione.
9. Ruling: il caso «pezzo 1 intatto» della 16p controlla l'assenza delle chiavi nuove, e l'identità byte per byte resta agli snapshot — la 16o non salva oggi l'hash dei file e cambiarla per questo sarebbe fragile — costo nullo.
10. Ruling: nessun nuovo `recordings_js` se le operazioni della 16o bastano (ruoli e registri); il Task 15 ne aggiunge solo se un caso lo richiede — costo nullo.
