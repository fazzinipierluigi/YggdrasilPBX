# Rubrica condivisa del tenant (Fase 3, pezzo 6) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** rubrica condivisa per tenant (nome, cognome, azienda, fino a 8 numeri con tipo, email, note) con CRUD, ricerca, importazione ed esportazione CSV tutto o niente; nome del chiamante dalla rubrica sulle chiamate in entrata, cercato al momento della chiamata con `CURL()` verso un listener del servizio su `127.0.0.1`; nome e id del contatto nel registro chiamate; modulo ACL `Contacts` (seed 8); REST, web, TUI, audit, backup; migrazione del tenant 18; prova end-to-end 16t. Nessun controllo nuovo in `check-security`.

**Architecture:**
- **Dominio** in `crates/yggdrasil-telephony/src/contacts/` (modulo nuovo): `model.rs` (tipi e costanti), `rules.rs` (validazione, `number_key`, `lookup_keys`, `fold`, `caller_label`, `dialplan_safe_name`, funzioni pure), `store.rs` (`ContactStore`, impostazioni, rekey), `csv.rs` (esportazione e lettura dell'importazione, pure); `migrations.rs` (18); `cdr/record.rs` (`Party.contact`); `config_gen.rs` e `config_gen_contacts.rs` nuovo (context `tenant-{slug}-cnam` e `Gosub`).
- **Server** in `crates/yggdrasil-server/src/`: modulo nuovo `contacts/` (`mod.rs`, `rest.rs`, `lookup.rs` con il listener interno e lo scrittore delle globali); `services/contacts.rs`; `services/audit.rs`, `services/settings.rs` (rekey), `cdr/writer.rs` e `services/cdr.rs` (nome e censura), `backup/catalog.rs`, `ui_contacts.rs`, `tui_channel/contacts.rs`.
- **ACL** in `crates/yggdrasil-acl/` (`Module::Contacts`, seed 8). **UI e TUI** sul modello dei pezzi precedenti: testi in `crates/yggdrasil-ui/src/contacts.rs`.

**Tech Stack:** Rust (Axum 0.8, `csv = "1.4"` nuovo (1.4.0), `encoding_rs` 0.8.42 e `unicode-normalization` 0.1.25 resi dirette senza alzare il `Cargo.lock`, `phonenumber` già usato, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `insta`, Asterisk 22.11 della release (`func_curl`, `func_uri`), SIPp e python3 nei container della prova.

**Spec:** `docs/superpowers/specs/2026-12-07-phase3-contacts-design.md` (autorità). Se l'esecutore la sposta, aggiorna questo riferimento nello stesso commit. Le prove del Task 1 e i loro vincoli: `docs/progress/tasks/2026-12-07-prova-rubrica.md`.

## Global Constraints

- **Git**
  - Branch `feat/phase3-contacts` da `develop` (`794d0bf`); spec e piano sono i primi commit. Il Task 1 può partire subito. Prima del Task 2 il branch si riallinea su `develop` con i pezzi 4 e 5 uniti: le migrazioni del tenant 16 e 17 e i controlli 16 e 17 devono esserci, altrimenti il Task 2 non parte (la 18 deve seguire la 17).
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON come nella spec (`ufficio`, `cellulare`, `casa`, `fax`, `altro`, `sempre`, `se_manca`, `mai`, `aggiungi`, `sostituisci`, `caller_name`, `contact`).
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
  - I test del listener interno si legano solo a `127.0.0.1` con porta 0: due agenti in parallelo non si contendono porte.
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC, `install.sh` e `pjsip.conf` non cambiano. Il listener interno ascolta solo su `127.0.0.1`.
- **Dati personali e segreti:**
  - Nomi, numeri, email e note dei contatti mai in log, audit, eventi o messaggi d'errore (gli errori citano tenant, riga, colonna e id). Test con il log catturato nei Task 4 e 5.
  - La chiave del listener interno mai in log, file, risposte REST né HTML; vive solo in memoria e nelle variabili globali di Asterisk.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI nel crate `yggdrasil-ui`; ogni messaggio che arriva al browser in `MANAGE_MESSAGES` (`crates/yggdrasil-ui/src/server/manage.rs`). Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Compatibilità:** con zero contatti, o con `caller_name = "mai"`, `extensions.conf` resta identico byte per byte. Gli snapshot `insta` esistenti (`crates/yggdrasil-telephony/tests/snapshots/*.snap`) e le asserzioni esistenti di `cdr_writer`, `cdr_export_api`, `ui_cdr`, `call_routes` non cambiano in nessun task: un `.snap` esistente modificato o un'asserzione esistente riscritta è un errore, non un aggiornamento da accettare. I record del registro senza `contact` si leggono come prima.
- **Valori**

  | Voce | Valore |
  |---|---|
  | collezione | `contacts` (tenant), `_id` ObjectId, JSON `id` |
  | campi | `first_name`, `last_name` (100), `company` (150), `email` (254), `notes` (2000, a capo ammessi), `numbers` 0-8 `{type, number}`; calcolati `numbers[].key`, `numbers[].digits`, `sort_key`, `search`, `created_at`, `updated_at`, `updated_by` |
  | tipi di numero | `ufficio`, `cellulare`, `casa`, `fax`, `altro` |
  | numero valido | tolti spazi `-` `.` `/` `(` `)`: `+` facoltativo e 2-20 cifre |
  | limiti | `MAX_CONTACTS = 20_000` per tenant; pagina di 50; `q` fino a 100 caratteri; importazione 5 MiB e 20 000 righe; 1000 id per cancellazione multipla; 100 errori riportati |
  | chiavi | `number_key` = E.164 di `cdr::number::normalize` o `#`+cifre; `lookup_keys` = chiave del numero, poi quella di `+<cifre>` se senza `+`/`00` e con 8+ cifre |
  | duplicati | ammessi con `duplicates`; nome: un contatto → il suo; stessa azienda non vuota → l'azienda; altrimenti il più vecchio (`created_at`, `_id`) |
  | nome mostrato | `nome cognome`, altrimenti azienda; per il telefono `dialplan_safe_name`: lettere e cifre Unicode, spazio, `. - ' & / ( ) +`, al massimo 50 caratteri |
  | impostazioni | `tenant_settings/_id: "contacts"`, `{caller_name: "sempre"\|"se_manca"\|"mai"}`, assente = `sempre` |
  | indici | `{numbers.key: 1}`, `{sort_key: 1, _id: 1}` |
  | migrazioni | tenant 18 (up: i due indici; down: cancella `contacts` e il documento `contacts` di `tenant_settings`, `$unset` di `caller.contact` e `callee.contact` in `cdr`); nessuna del controllo |
  | ACL | `Module::Contacts` («Rubrica»); seed versione 8: `tenant-admin` `Scrittura`, `privacy-admin` `Nessuno`; `Elenco` elenco, ricerca e `lookup`; `Lettura` dettaglio, esportazione, impostazioni; `Scrittura` il resto |
  | REST | §12 della spec: `/{t}/contacts`, `/{t}/contacts/{id}`, `/contacts/delete`, `/contacts/lookup`, `/contacts/export`, `/contacts/import`, `/contacts/settings` |
  | listener interno | `127.0.0.1:0`, `GET /cnam/{slug}?n=&c=&d=` con query percent-decodificata (`Query` di axum), chiave di 32 byte esadecimale solo nell'intestazione `X-Ygg-Key` (mai in URL), 403 a corpo vuoto, risposta sempre 200 testo o vuota con `Content-Length` e una sola scrittura, 500 ms lato server; `d` validato e ignorato (solo rubrica condivisa) |
  | globali di Asterisk | prima `YGG_LOOKUP_KEY`, poi `YGG_LOOKUP` (`http://127.0.0.1:<porta>`, senza barra finale) via `AriClient::set_global_variable` (`POST /ari/asterisk/variable`) all'avvio, a ogni connessione di ARI e ogni 30 s; mai `CURLOPT` globale |
  | subroutine | `tenant-{slug}-cnam`, `s`: guardia `YGG_CNAM` (`GotoIf` se non vuota, poi `Set(YGG_CNAM=1)`), `YGG_LOOKUP` vuota → `out`, `CURLOPT(conntimeout)=1`, `CURLOPT(httptimeout)=1` (secondi), `CURLOPT(failurecodes)=400,401,403,404,500,502,503`, `CURLOPT(httpheader)=X-Ygg-Key: ${YGG_LOOKUP_KEY}`, `Set(R=${CURL(…&d=${URIENCODE(${ARG1})})})`, `LEN(R)=0` → `out`, `Set(CALLERID(name)=${R})`, `out`: `Return()`; nessun `ExecIf` (spec §9.2) |
  | `Gosub` | uno per ramo di destinazione: nella rotta dopo registrazione e `GotoIf` delle regole, prima della destinazione predefinita; come primo passo di ogni estensione di `tenant-{slug}-in_{rotta}`; argomento `<tipo>:<numero>` della destinazione di quel ramo; solo con contatti e `caller_name` diverso da `mai` |
  | rigenerazione | solo al passaggio 0 ↔ almeno un contatto e da/verso `mai` |
  | registro | `Party.contact: Option<String>`; nome e id dal contatto cercato dal registro per ogni parte `External`, anche con `mai`; senza contatto il nome del canale alla prima apparizione, mai quello degli eventi dopo il `Gosub`; censura come i nomi esterni, `contact` tolto con il nome |
  | CSV | `ID;Nome;Cognome;Azienda;Email;Ufficio;Cellulare;Casa;Fax;Altro;Note`; BOM, `;`, CRLF, `csv_field`; più numeri dello stesso tipo separati da `, `; importazione UTF-8 o Windows-1252, separatore `;`/`,`/tab dall'intestazione, sinonimi, apostrofo tolto davanti a `= + - @` |
  | importazione | `mode=aggiungi\|sostituisci`, `dry_run`; tutto o niente; «sostituisci» toglie i mancanti dopo aver scritto gli altri |
  | TUI | cartella `/srv/yggdrasil-import/<slug>/`; esportazione `rubrica-<AAAAMMGG-hhmmss>.csv` `0600` |
  | audit | `contact.create`, `contact.update`, `contact.delete`, `contacts.delete`, `contacts.import`, `contacts.export`, `contacts.settings` (oggetti senza dati personali) |
  | `check-security` | nessun controllo nuovo; il 18 resta libero |
  | prova | sezione `16t` dopo la «16o (fine)», su debian-12 e alpine-3.22; interni 176 e 177, DID `0612000176` e `0612000177`; 23 casi |

## Ordine e parallelismo (nota per l'esecutore)

- Il **Task 1** (prove preliminari) è chiuso e il cancello è passato: il suo testo resta com'era; i suoi «Vincoli per i task successivi» (`docs/progress/tasks/2026-12-07-prova-rubrica.md`) prevalgono e sono già nella spec (§9, §11, §14, Ruling 29-31) e in questo piano (Valori, Task 3 e 5, Task 8).
- Il **Task 2** (contratti: tipi, costanti, ACL e seed 8, migrazione 18, catalogo del backup, `Party.contact`, `Permissions.contacts`, stub dei servizi, del router e del listener, cablaggio in `AppState`, `lib.rs` e `lifecycle.rs`) viene da solo, dopo il riallineamento.
- Il **Task 3** (dominio: regole, store, CSV) viene da solo: servizi e nome del chiamante ne usano le funzioni vere.
- Dopo il Task 3, **in parallelo** in worktree separati:
  - **Task 4** (servizi, REST, importazione ed esportazione, impostazioni, rekey, audit) — tocca solo `services/contacts.rs`, `contacts/rest.rs`, `services/audit.rs` (costanti), `services/settings.rs` (rekey) e i suoi test;
  - **Task 5** (nome del chiamante e registro) — tocca solo `contacts/lookup.rs`, `config_gen_contacts.rs`, le righe del `Gosub` e del caricamento in `config_gen.rs`, `cdr/writer.rs`, `services/cdr.rs` (censura) e i suoi test.
  `contacts/mod.rs`, `tenant.rs` (`AppState`), `lib.rs`, `lifecycle.rs` e le firme di `services/contacts.rs` li scrive il Task 2: gli altri non li modificano, salvo i corpi delle funzioni assegnate. Le suite Mongo girano una alla volta, sotto lucchetto.
- Il **Task 6** (web) e il **Task 7** (TUI) dopo i Task 4 e 5, **in parallelo**. Il Task 6 scrive e committa per primi i testi condivisi e i tipi delle server function (Step 1); il Task 7 parte da quel commit.
- Il **Task 8** (prova end-to-end 16t e documenti) alla fine, da solo.

## Review Focus

1. **La rubrica non rompe mai una chiamata**: globale vuota, porta chiusa, server lento, MongoDB fermo, chiave sbagliata e risposte d'errore con un corpo (scartate da `failurecodes`) lasciano passare la chiamata con il nome del provider entro 1 s in più; una sola `CURL()` per chiamata, nel ramo della destinazione vera; nessuna chiamata cambia destinazione. Test nel Task 5 (`lookup_never_fails_the_call`, `lookup_times_out_server_side`, `gosub_per_destination_branch`, `cnam_subroutine_form`), casi 15 e 9 della 16t.
2. **Tenant senza rubrica identico a oggi**: con zero contatti o `mai`, `extensions.conf` byte per byte uguale e snapshot esistenti invariati; il context compare e scompare con il primo e l'ultimo contatto. Test nel Task 5 (`no_contacts_no_cnam`, `cnam_only_with_contacts_and_mode`), caso 17.
3. **Nessuna iniezione**: il nome che torna al dialplan passa da `dialplan_safe_name`; numero e nome del canale entrano nella URL solo con `URIENCODE`; l'esportazione usa `csv_field`; l'importazione non esegue nulla e toglie solo l'apostrofo di protezione. Test nel Task 3 (`dialplan_safe_name_rules`, `export_neutralizes_formulas`), caso 14.
4. **Una sola normalizzazione e un solo tenant**: `number_key`/`lookup_keys` usate da salvataggio, listener, registro e ricerca; rekey al cambio del Paese; il listener legge solo il tenant dello slug. Test nel Task 3 (`same_key_everywhere`), Task 4 (`country_change_rekeys`), Task 5 (`lookup_is_tenant_scoped`), casi 10, 19 e 20.
5. **Dati personali al loro posto**: nessun nome, numero, email o nota nei log e nell'audit; `Elenco` non vede email e note; il registro censura nome e `contact` insieme; importazione tutto o niente. Test nel Task 4 (`import_is_all_or_nothing`, `logs_and_audit_carry_no_contact_data`, `elenco_hides_email_and_notes`), Task 5 (`censored_name_drops_contact`), casi 1, 4, 18 e 23.

---

### Task 1: Prove preliminari (cancello del piano)

**Files:**
- Create: `docs/progress/tasks/2026-12-07-prova-rubrica.md`
- Create: `packaging/test/sipp/spike-contacts/` (sul modello di `packaging/test/sipp/spike-security/`: `extensions.conf` con un DID di prova e il `Gosub` della spec §9.2, server HTTP in python3 che registra le richieste e risponde subito, lento, con 403/500 o mai, scenari SIPp con e senza nome del provider, script della prova)

Domande della spec §20, ognuna con l'evidenza (comando, uscita) nel documento; dove la documentazione tace, **[ASSUNZIONE]**.

- [x] **Step 1: Moduli e tempi** sull'Asterisk 22.11 della release: `func_curl`, `res_curl`, `func_uri` caricati; latenza aggiunta da `CURL()` verso `127.0.0.1` su 100 chiamate SIPp (mediana e 95° percentile).
- [x] **Step 2: Timeout e risposte**: opzioni di `CURLOPT` per connessione e tempo totale (nomi, unità, valore per 1 s); comportamento con porta chiusa, server muto, 403 e 500 (valore restituito da `CURL()`, uso di `failonerror`); `CURLOPT(httpheader)` in 22.11; un errore di `CURL()` scrive l'URL nel log di Asterisk?
- [x] **Step 3: Globali e nome**: una variabile da `POST /asterisk/variable` dopo `module reload pbx_config`, dopo la ricarica del supervisore e dopo un riavvio; `Set(CALLERID(name)=…)` con accenti UTF-8, apostrofo, `&`, `/`, parentesi nel `From` dell'INVITE verso l'interno, lunghezza massima; nome del provider in `CALLERID(name)` prima del `Gosub`; il nome arriva ai membri di `Queue()`, ring group e follow-me; che cosa vede il collettore del registro.
- [x] **Step 4: Rust**: crate `csv` 1.x (data di pubblicazione più vecchia di due settimane, licenza), `encoding_rs` e `unicode-normalization` alle versioni del `Cargo.lock`.
- [x] **Step 5: Vincoli e commit.** In fondo al documento «Vincoli per i task successivi» con ogni contraddizione rispetto a spec e piano, la correzione e il task che la applica (in particolare: forma della subroutine, chiave nell'intestazione o nel percorso, opzioni di `CURLOPT`, frequenza della riscrittura delle globali). Se `CURL()` non rispetta un tempo massimo di 2 s o la chiave non si può tenere fuori dai log: fermarsi e chiedere. Commit `test: prove preliminari del nome del chiamante dalla rubrica`.

### Task 2: Contratti — tipi, ACL, migrazione 18 e cablaggio

**Files:**
- Create: `crates/yggdrasil-telephony/src/contacts/mod.rs`, `model.rs` (vero), `rules.rs`, `store.rs`, `csv.rs` (stub), `crates/yggdrasil-server/src/contacts/mod.rs`, `rest.rs`, `lookup.rs` (stub), `crates/yggdrasil-server/src/services/contacts.rs` (stub)
- Modify: `crates/yggdrasil-acl/src/module.rs` (`Contacts`), `crates/yggdrasil-acl/src/seed.rs` (versione 8), `crates/yggdrasil-telephony/src/lib.rs`, `crates/yggdrasil-telephony/src/migrations.rs` (18), `crates/yggdrasil-telephony/src/cdr/record.rs` (`Party.contact`), `crates/yggdrasil-server/src/backup/catalog.rs` (`contacts` incluso), `crates/yggdrasil-server/src/lib.rs` (router montato), `crates/yggdrasil-server/src/tenant.rs` (`AppState.contacts_lookup`), `crates/yggdrasil-server/src/lifecycle.rs` (avvio di `contacts::lookup::run`, non in modalità setup), `crates/yggdrasil-ui/src/server/manage.rs` (`Permissions.contacts` con `serde(default)`), `Cargo.toml` dei crate (`csv = "1.4"`, `encoding_rs` 0.8.42, `unicode-normalization` 0.1.25, versioni del `Cargo.lock` invariate salvo `csv` e `csv-core` nuovi)
- Test: `crates/yggdrasil-acl/tests/seed.rs`, `crates/yggdrasil-telephony/tests/contacts_store.rs` (nuovo, Mongo), `crates/yggdrasil-server/tests/backup_mongo.rs`, unitari in `model.rs` e `record.rs`

**Interfaces:**
- Consumes: Task 1 (vincoli).
- Produces (in `yggdrasil_telephony::contacts`):
  - costanti `CONTACTS_COLLECTION = "contacts"`, `CONTACTS_SETTINGS_ID = "contacts"`, `MAX_CONTACTS: u64 = 20_000`, `MAX_NUMBERS = 8`, `PAGE_SIZE = 50`, `MAX_QUERY_CHARS = 100`, `MAX_IMPORT_BYTES = 5 * 1024 * 1024`, `MAX_IMPORT_ROWS = 20_000`, `MAX_REPORTED_ERRORS = 100`, `MAX_DELETE_IDS = 1000`, `MAX_CALLER_NAME_CHARS = 50`;
  - `enum NumberType { Ufficio, Cellulare, Casa, Fax, Altro }`, `struct ContactNumber { r#type, number }`, `struct StoredNumber { r#type, number, key, digits }`, `struct ContactFields { first_name, last_name, company, email, notes, numbers: Vec<ContactNumber> }`, `struct ContactPatch` (ogni campo `Option`, `fn apply(self, &mut ContactFields)`), `struct Contact` (documento: `id`, campi, `numbers: Vec<StoredNumber>`, `sort_key`, `search`, `created_at`, `updated_at`, `updated_by`), `struct ContactMatch { id, label, company, created_at }`, `struct ContactPage { items, total, page, page_size }`;
  - `enum CallerNameMode { Sempre, SeManca, Mai }` (`sempre`, `se_manca`, `mai`, predefinito `Sempre`), `struct ContactsSettings { caller_name }`, `enum ImportMode { Aggiungi, Sostituisci }`;
  - `struct FieldError { field: &'static str, message: String }`; `struct RowError { row: usize, column: String, message: String }`;
  - firme (stub) di `rules`: `validate_contact(&ContactFields) -> Result<(), FieldError>`, `number_key(raw, country) -> Option<String>`, `lookup_keys(raw, country) -> Vec<String>`, `fold(&str) -> String`, `contact_label(&ContactFields) -> String`, `caller_label(&[ContactMatch]) -> Option<String>`, `dialplan_safe_name(&str) -> Option<String>`;
  - firme (stub) di `store`: `ContactStore { db, collection, owner: Option<String> }` con `shared(db)`, `list(q, page)`, `get(id)`, `create(fields, by, country)`, `update(id, patch, by, country)`, `delete(id)`, `delete_many(ids)`, `count()`, `find_by_keys(keys) -> Vec<ContactMatch>`, `duplicates(keys, except)`, `rekey(country)`, `apply_import(&ImportPlan, by, country)`; `load_contacts_settings(db)`, `save_contacts_settings(db, &ContactsSettings)` (veri, piccoli);
  - firme (stub) di `csv`: `export_header()`, `export_row(&Contact) -> String`, `parse_import(&[u8]) -> Result<ParsedFile, ImportReject>` (`ParsedFile { rows: Vec<ParsedRow>, warnings }`, `ParsedRow { line, id: Option<ObjectId>, fields }`), `plan_import(existing_ids, count, ParsedFile, mode) -> ImportPlan { create, update, delete, warnings, errors }`.
- Produces (ACL e dati): `Module::Contacts`; seed versione 8 vero (passi idempotenti sul modello della 7); migrazione 18 vera (Valori); `Party.contact` con `serde(default, skip_serializing_if = "Option::is_none")`; `contacts` in `TENANT_INCLUDED`.
- Produces (server):
  - `contacts::lookup::LookupShared { addr: Mutex<Option<SocketAddr>>, key: String, hits, misses, refused, errors: AtomicU64, last_hit: Mutex<Option<DateTime>> }` con un costruttore che genera la chiave; `contacts::lookup::run(state, shutdown)` (stub: non apre nulla); `contacts::lookup::lookup_name(state, slug, number, current_name, destination) -> Option<String>` (stub `None`);
  - `contacts::rest::router(state)` (stub con le dichiarazioni dei permessi di §12 e handler che rispondono 501);
  - `services::contacts` con le firme di `list`, `get`, `create`, `update`, `delete`, `delete_many`, `lookup`, `export_csv`, `import_csv`, `settings_get`, `settings_set` (stub).

- [x] **Step 1: Scrivere i test falliti:** `module_serializes_as_the_variant_name` con `Contacts`; (`seed.rs`) `seed_8_grants_contacts_to_builtin_roles_idempotently` e `seed_8_down_revokes_contacts`; `number_type_and_modes_serde` (valori italiani, predefiniti), `party_without_contact_round_trips`; (`contacts_store.rs`) `migration_18_up_creates_indexes_and_down_drops_data`, `settings_absent_is_sempre`; (`backup_mongo.rs`) `every_collection_is_classified_exactly_once` con `contacts`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-acl --lib`, poi `… -p yggdrasil-telephony --lib contacts`, poi sotto lucchetto, una alla volta, `… -p yggdrasil-acl --test seed`, `… -p yggdrasil-telephony --test contacts_store`, `… -p yggdrasil-server --test backup_mongo`. Atteso: FAIL.
- [x] **Step 3: Implementare** tipi, ACL, seed, migrazione, catalogo, stub e cablaggio. Nessun comportamento visibile cambia; nessun listener si apre.
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto `--test cdr_writer`, `--test ui_routes_declared` e `--test public_routes`. Atteso: PASS, asserzioni esistenti invariate e `git status` senza `.snap` modificati.
- [x] **Step 5: Commit** `feat: contratti della rubrica`.

### Task 3: Dominio — regole, archivio e CSV

**Files:**
- Modify: `crates/yggdrasil-telephony/src/contacts/rules.rs`, `store.rs`, `csv.rs`
- Create: `crates/yggdrasil-telephony/tests/contacts_rules.rs`, `crates/yggdrasil-telephony/tests/contacts_csv.rs`
- Test: `crates/yggdrasil-telephony/tests/contacts_store.rs` (Mongo)

**Interfaces:**
- Consumes: Task 2 (tipi, firme, costanti), `cdr::number::normalize`, `cdr::export::csv_field`.
- Produces: le funzioni di Task 2 vere, secondo la spec §6.2, §6.3, §7, §8 e §14; `ContactStore::list` con la ricerca della spec §8.2 (escape dei metacaratteri del `$regex`, funzione testata in `contacts_rules.rs`: `regex_escape_covers_metacharacters`); `find_by_keys` con l'ordine `created_at`, `_id`; `apply_import` con l'ordine della spec §6.5 (scrittura in blocco, poi cancellazione dei mancanti).

- [x] **Step 1: Scrivere i test falliti:** (`contacts_rules.rs`) `validate_contact_rules` (nome o azienda, lunghezze in caratteri, controlli, numero `12a`, 9 numeri, stesso numero due volte, email), `number_key_forms` (`02 1234567`, `+39 02 1234567`, `0039…`, numero breve `112` → `#112`), `lookup_keys_tries_plus_digits`, `same_key_everywhere` (Review Focus 4: le forme dello stesso numero danno una chiave comune), `fold_strips_accents_and_case`, `regex_escape_covers_metacharacters`, `caller_label_rules` (uno, stessa azienda, aziende diverse → il più vecchio), `dialplan_safe_name_rules` (Review Focus 3: `${SHELL(id)}`, `"`, `;`, `,`, a capo, 60 caratteri, solo simboli → `None`, «Nicolò D'Amico» intatto); (`contacts_csv.rs`) `export_header_and_row` (colonne, BOM, CRLF, numeri dello stesso tipo con `, `, note con a capo), `export_neutralizes_formulas`, `import_utf8_bom_semicolon`, `import_windows_1252_comma_warns`, `import_tab_separator`, `header_synonyms_and_unknown_column_warning`, `duplicate_column_is_error`, `apostrophe_before_formula_is_stripped`, `row_errors_carry_row_and_column_never_value`, `errors_capped_at_100`, `only_header_is_rejected`, `too_many_rows`, `plan_aggiungi_and_sostituisci` (ID esistente, sconosciuto, ripetuto; conteggi; limite del tenant), `export_then_import_is_a_no_op`; (`contacts_store.rs`) `create_get_update_delete`, `patch_keeps_absent_fields`, `list_pages_and_sorts`, `search_and_words_digits_accents`, `search_20000_under_50ms` (misura con margine, `#[ignore]` solo se il tempo del container lo rende instabile, deciso e scritto nel commit), `find_by_keys_duplicate_rule`, `duplicates_reported`, `max_contacts_enforced`, `rekey_after_country_change`, `apply_import_sostituisci_keeps_ids_and_deletes_after_writing`, `delete_many_limit`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test contacts_rules`, poi `… --test contacts_csv`, poi sotto lucchetto `… -p yggdrasil-telephony --test contacts_store`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi `… -p yggdrasil-telephony --test cdr_export` (invariato). Atteso: PASS.
- [x] **Step 5: Commit** `feat: dominio della rubrica: regole, archivio e CSV`.

### Task 4: Servizi, REST, importazione ed esportazione (parallelo al Task 5)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/contacts.rs`, `crates/yggdrasil-server/src/contacts/rest.rs`, `crates/yggdrasil-server/src/services/audit.rs` (costanti), `crates/yggdrasil-server/src/services/settings.rs` (rekey al cambio di `default_country`)
- Create: `crates/yggdrasil-server/tests/contacts_api.rs` (Mongo)
- Test: `crates/yggdrasil-server/tests/contacts_api.rs` (il rekey si prova qui, chiamando il servizio delle impostazioni); `ui_cdr.rs` e `schedules.rs` solo eseguiti, non modificati

**Interfaces:**
- Consumes: Task 3 (dominio), Task 2 (firme, `LookupShared` per le statistiche in `settings_get`).
- Produces:
  - i servizi del Task 2 veri, con permessi, audit (spec §16, oggetti senza dati personali), messaggi 422 con `field` e `RowError`, `duplicates` nelle risposte di `create` e `update`;
  - `regenerate_and_reload` chiamata solo al passaggio 0 ↔ almeno un contatto (creazione, cancellazione, cancellazione multipla, importazione) e al cambio di `caller_name` da o verso `mai`;
  - le rotte della spec §12 con `RequiredPermission`, il corpo dell'importazione limitato a 5 MiB (413 oltre, senza leggerlo tutto), l'esportazione con `Content-Disposition`;
  - il rekey nel salvataggio delle impostazioni del tenant quando `default_country` cambia.

- [x] **Step 1: Scrivere i test falliti** (`contacts_api.rs`): `every_route_is_declared_with_its_level` (200/403 per `Elenco`, `Lettura`, `Scrittura`, senza modulo), `elenco_hides_email_and_notes`, `create_returns_duplicates`, `put_without_numbers_keeps_them` (lezione del pezzo 1), `validation_errors_name_the_field`, `bulk_delete_limit_and_audit`, `lookup_reports_keys_and_match`, `export_csv_headers_and_filter`, `import_dry_run_writes_nothing`, `import_is_all_or_nothing`, `import_aggiungi_and_sostituisci_counts_and_audit`, `import_body_over_5_mib_is_413`, `regeneration_only_on_zero_crossing_and_mode` (contatore di rigenerazione nel finto), `settings_get_and_put`, `country_change_rekeys` (Review Focus 4), `logs_and_audit_carry_no_contact_data` (Review Focus 5, log catturato), `tenant_isolation`.
- [x] **Step 2: Eseguire** sotto lucchetto `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test contacts_api`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto, una alla volta, `--test ui_cdr` (pagina delle impostazioni del tenant), `--test schedules` e `--test ui_routes_declared`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: REST, importazione ed esportazione della rubrica`.

### Task 5: Nome del chiamante e registro chiamate (parallelo al Task 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/contacts/lookup.rs`, `crates/yggdrasil-telephony/src/config_gen.rs` (solo `load_tenant` con lo stato della rubrica e la riga del `Gosub` in `inbound_trunk_context`), `crates/yggdrasil-server/src/cdr/writer.rs`, `crates/yggdrasil-server/src/services/cdr.rs` (`censor_party`)
- Create: `crates/yggdrasil-telephony/src/config_gen_contacts.rs`, `crates/yggdrasil-telephony/tests/contacts_dialplan.rs` (snapshot `insta` nuovi), `crates/yggdrasil-server/tests/contacts_lookup.rs` (Mongo; client HTTP su `127.0.0.1`)
- Test: `crates/yggdrasil-server/tests/cdr_writer.rs` (solo test nuovi in fondo), `crates/yggdrasil-server/tests/ui_cdr.rs` (solo test nuovi)

**Interfaces:**
- Consumes: Task 1 (vincoli 1-5, 7, 9-13: forma della subroutine, opzioni di `CURLOPT`, `failurecodes`, chiave nell'intestazione, ordine delle globali, corpo in una scrittura, percent-encoding, nome del registro), Task 3 (`lookup_keys`, `find_by_keys`, `caller_label`, `dialplan_safe_name`, impostazioni), Task 2 (`LookupShared`, `run`, `Party.contact`).
- Produces:
  - `contacts::lookup::run` vero: listener su `127.0.0.1:0`, rotta `GET /cnam/{slug}` (spec §9.1) con chiave solo in `X-Ygg-Key`, query decodificata, risposta con `Content-Length` in una sola scrittura, tempo massimo di 500 ms, statistiche; scrittura delle globali (spec §9.3: prima la chiave, poi l'indirizzo) all'avvio, a ogni connessione di ARI (l'aggancio lo sceglie il Task 2 in `lifecycle.rs`) e ogni 30 s;
  - `lookup_name` vero con le regole di `caller_name` (spec §6.4: `se_manca` quando `c` è vuoto o uguale al numero) e il tenant solo dallo slug; `d` validato e ignorato;
  - `config_gen_contacts::cnam_context(slug) -> String` (subroutine dei Valori) e `config_gen_contacts::cnam_gosub(slug, &Destination) -> String`, usata in `inbound_trunk_context` prima dei passi della destinazione predefinita e come primo passo di ogni estensione di `tenant-{slug}-in_{rotta}`, per i tenant con almeno un contatto e `caller_name` diverso da `mai`;
  - registro: nome e `contact` per le parti `External` dalla ricerca del registro (spec §11), nome del canale alla prima apparizione quando non c'è contatto, censura che toglie `contact` con il nome.

- [x] **Step 1: Scrivere i test falliti:** (`contacts_dialplan.rs`) `no_contacts_no_cnam` (Review Focus 2: testo uguale a quello senza la rubrica), `cnam_only_with_contacts_and_mode` (snapshot del context e di una rotta con il `Gosub`, anche con limite di canali e `any`), `gosub_per_destination_branch` (rotta con due regole d'orario: un `Gosub` prima della destinazione predefinita e uno in testa a ogni estensione di `tenant-{slug}-in_{rotta}`, ognuno con la propria destinazione, nessuno prima dei `GotoIf` delle regole), `cnam_subroutine_form` (guardia `YGG_CNAM` prima di `httpheader`, `failurecodes`, nessun `ExecIf`, `Return` su ogni ramo), `mode_mai_no_cnam`; (`contacts_lookup.rs`) `listener_binds_loopback_only`, `wrong_or_missing_key_is_403_empty`, `key_in_query_or_path_is_refused`, `query_is_percent_decoded` (`%2B39…` diventa `+39…`), `response_has_content_length_single_write`, `destination_is_validated_and_ignored`, `lookup_modes_sempre_se_manca_mai`, `lookup_forms_national_and_international`, `lookup_duplicate_rule`, `lookup_is_tenant_scoped` (Review Focus 4), `suspended_tenant_and_bad_slug_are_empty`, `lookup_times_out_server_side` (Mongo lento simulato), `lookup_never_fails_the_call` (risposte per ogni guasto della spec §9.4), `globals_written_on_start_and_reconnect` (ARI finto: chiave prima dell'indirizzo, indirizzo senza barra finale), `stats_count_hits_misses_refused`, `logs_never_carry_number_name_or_key`; (`cdr_writer.rs`) `inbound_caller_gets_contact_name_and_id`, `outbound_callee_gets_contact_name`, `contact_name_even_with_mode_mai`, `no_contact_keeps_channel_name`, `name_changed_after_gosub_is_ignored` (evento `ChannelCallerId` con il nome della subroutine: il record tiene il contatto o il nome della prima apparizione); (`ui_cdr.rs`) `censored_name_drops_contact`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test contacts_dialplan`, poi sotto lucchetto, una alla volta, `… -p yggdrasil-server --test contacts_lookup`, `--test cdr_writer`, `--test ui_cdr`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi `… -p yggdrasil-telephony --test config_gen`, `--test routing`, `--test call_apps_dialplan` e sotto lucchetto `… -p yggdrasil-server --test call_routes` e `--test cdr_export_api`. Atteso: PASS, nessun `.snap` esistente modificato.
- [x] **Step 5: Commit** `feat: nome del chiamante dalla rubrica e nome nel registro`.

### Task 6: Pannello web (parallelo al Task 7)

**Files:**
- Create: `crates/yggdrasil-ui/src/contacts.rs` (testi), `crates/yggdrasil-ui/src/server/contacts.rs` (server function e viste), `crates/yggdrasil-ui/src/pages/contacts.rs`, `crates/yggdrasil-server/src/ui_contacts.rs`, `crates/yggdrasil-server/tests/ui_contacts.rs` (Mongo)
- Modify: `crates/yggdrasil-ui/src/lib.rs`, `crates/yggdrasil-ui/src/app.rs` (rotte), `crates/yggdrasil-ui/src/layout.rs` (voce «Rubrica» dopo «Telefoni»), `crates/yggdrasil-ui/src/server/manage.rs` (`MANAGE_MESSAGES`), `crates/yggdrasil-ui/src/pages/cdr.rs` (link al contatto), `crates/yggdrasil-server/src/ui_auth.rs` (`UI_PAGES`, `UI_SERVER_FNS`)
- Test: `crates/yggdrasil-server/tests/ui_contacts.rs`, `ui_routes_declared.rs`, `ui_cdr.rs`, `crates/yggdrasil-ui/tests/no_raw_controls.rs`, `crates/yggdrasil-ui/tests/security_text.rs`

**Interfaces:**
- Consumes: Task 4 e 5 (servizi, viste, statistiche).
- Produces: in `yggdrasil_ui::contacts` almeno `PAGE_TITLE = "Rubrica"`, `TAB_CONTACTS = "Contatti"`, `TAB_IMPORT_EXPORT = "Importa ed esporta"`, `TAB_SETTINGS = "Impostazioni"`, `NEW_CONTACT = "Nuovo contatto"`, `fn number_type_label(NumberType) -> &'static str`, `fn caller_name_label(CallerNameMode) -> &'static str` con le spiegazioni, `IMPORT_MODE_*`, `REPLACE_CONFIRM`, `DUPLICATES_NOTE`, `LOOKUP_TEST_*`, i messaggi dei 422 e delle righe dell'importazione. Tutti i messaggi che arrivano al browser in `MANAGE_MESSAGES`.

- [x] **Step 1: Scrivere e committare per primi** i testi di `yggdrasil-ui` e i tipi delle server function (commit `feat: testi condivisi della rubrica`): il Task 7 parte da qui.
- [x] **Step 2: Scrivere i test falliti:** (`ui_contacts.rs`) pagina 200 per `Elenco` senza colonna email, 403 senza modulo, form 200 per `Scrittura` e rifiutato per `Lettura`; server function di creazione con `duplicates`, cancellazione multipla, impostazioni, prova di un numero; HTML senza note per `Elenco`; (`ui_cdr.rs`) link al contatto solo con `Contacts: Lettura`; (`security_text.rs`) ogni testo nuovo in `MANAGE_MESSAGES`.
- [x] **Step 3: Eseguire** sotto lucchetto `… --test ui_contacts`, `--test ui_cdr`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test ui_routes_declared`, `… -p yggdrasil-ui --test no_raw_controls` e `… -p yggdrasil-ui --test security_text`. Atteso: FAIL.
- [x] **Step 4: Implementare** con Tabs, Data Grid, Input, Textarea, Select, RadioGroup, Card, Badge, Table, Button, Alert, AlertDialog e toast Sonner (spec §13), a tutta larghezza; caricamento del file con lo schema della pagina dell'audio.
- [x] **Step 5: Eseguire i test.** Atteso: PASS. Screenshot chiaro e scuro a 1440 e a 390 dell'elenco, del form con tre numeri, dell'anteprima con errori e delle impostazioni; guardati, correggere quello che si taglia o esce dalla scheda.
- [x] **Step 6: Commit** `feat: rubrica nel pannello`.

### Task 7: TUI (parallelo al Task 6, dopo il suo Step 1)

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/contacts.rs`, `crates/yggdrasil-server/src/tui_channel/contacts.rs`, `crates/yggdrasil-tui/tests/render_contacts.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `crates/yggdrasil-tui/src/ui/mod.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`, `crates/yggdrasil-server/src/tui_channel/mod.rs`
- Test: `crates/yggdrasil-tui/tests/render_contacts.rs`, `crates/yggdrasil-server/tests/tui_channel.rs` (Mongo)

**Interfaces:**
- Consumes: Task 4 e 5 (servizi), Task 6 Step 1 (testi).
- Produces: `Op::ContactsList { q, page }`, `Op::ContactGet { id }`, `Op::ContactSave { id: Option<String>, payload }`, `Op::ContactDelete { id }`, `Op::ContactsDelete { ids }`, `Op::ContactLookup { number }`, `Op::ContactsImportPath { file, mode, dry_run }`, `Op::ContactsExportPath { q }`, `Op::ContactsSettingsGet`, `Op::ContactsSettingsSet { caller_name }`, con i nomi della spec §15 in `Op::name`; lettura e scrittura nella cartella `/srv/yggdrasil-import/<slug>/` con `read_import_file` e un file d'uscita `0600`.

- [x] **Step 1: Scrivere i test falliti:** render dell'elenco (con e senza ricerca), del form con i numeri, dell'anteprima con errori e delle impostazioni; in `tui_channel.rs` le dieci operazioni con gli stessi codici e messaggi della REST, rifiutate senza il modulo, `contacts_import_path` con un nome di file che esce dalla cartella (`..`) rifiutato, `contacts_export_path` che scrive un file `0600`, `contacts_list` con il JSON che usa la prova.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-tui --test render_contacts`, poi sotto lucchetto `… -p yggdrasil-server --test tui_channel`. Atteso: FAIL.
- [x] **Step 3: Implementare** con i testi di `yggdrasil-ui`.
- [x] **Step 4: Eseguire i test.** Atteso: PASS.
- [x] **Step 5: Commit** `feat: rubrica nella TUI`.

### Task 8: Prova end-to-end 16t e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16t` dopo la «16o (fine)», prima dei controlli finali sui permessi dei file), `packaging/test/sipp/run.sh` (UAS che registra il `From`, chiamate del provider con e senza nome), `README.md`, `packaging/README.md`, `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`
- Create: `packaging/test/sipp/contacts16t/` (scenari SIPp e i CSV di prova: UTF-8 con BOM, Windows-1252, con errori, oltre 5 MiB generato al momento)

**Interfaces:**
- Consumes: tutto.
- Produces: la sezione 16t con i 23 casi della spec §19; interni 176-177, rotte `ct16t` e `ct16t2`, contatti e file di prova ripuliti a fine sezione (numeri, DID e nomi verificati liberi rispetto a 16a-16s prima di scriverla).

- [x] **Step 1: Scrivere la sezione 16t**: preparazione (interni, rotte, utenti con `Contacts: Elenco` e senza modulo, SHA-256 di `extensions.conf` prima del primo contatto) e i 23 casi; il caso 9 aggiunge una regola d'orario attiva verso 177 e controlla nel log delle richieste del listener (contatori) una sola richiesta con `d=extension:177`; il caso 11 conferma i `failurecodes` estesi del vincolo 3 (una risposta 404 con corpo da un ascoltatore di prova non diventa il nome); la 16t non carica moduli di Asterisk assenti (vincolo 14); il caso 15 riscrive `YGG_LOOKUP` via ARI su una porta chiusa e aspetta la riscrittura del servizio; il caso 23 cerca nomi, numeri, email e chiave nei log del servizio, in `audit_log` e nel log di Asterisk.
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0, 16a-16t verdi.
- [x] **Step 4: Lo stesso su `alpine-3.22`.** Atteso: exit 0, 16a-16t verdi.
- [x] **Step 5: Eseguire i test per crate e per suite, uno alla volta** (mai l'intera workspace), più clippy e fmt. Atteso: 0 falliti, nessun container rimasto, nessun `.snap` esistente modificato.
- [x] **Step 6: Aggiornare README, `packaging/README.md`, roadmap, JOURNAL e STATE** con esiti, numero di verifiche per sistema, latenza misurata della ricerca, limiti reali (nessun telefono fisico; formati vCard, Google e Outlook nel backlog; nome solo in entrata; verbosità di Asterisk da non alzare a 3 o più in produzione perché mostra la chiave, vincolo 6) e i Ruling di questo piano.
- [x] **Step 7: Commit** `test: prova end-to-end della rubrica condivisa`.

### Task 9: Riallineamento al nuovo processo di test (develop cad2d0a)

- [x] Commit delle correzioni rimaste aperte (CSV, archivio, TUI, pannello)
- [x] Merge di `develop` e spostamento dei test nuovi in `tests/it/`
- [x] Test dei crate toccati con `packaging/dev/test.sh`, clippy e fmt
- [ ] Merge locale su `develop`

### Task 10: Esportazione della rubrica dalla TUI che funziona davvero

- [x] `contacts_export_path` scrive in `/var/lib/yggdrasil/exports/<slug>/` (scrivibile dal servizio con systemd e OpenRC), file `0600` come da spec; la risposta riporta il percorso completo; test
- [x] 16t: il caso diventa «l'esportazione riesce, file 0600 dell'utente di servizio nella cartella di esportazione», pulizia del file a fine sezione; README e `packaging/README.md` aggiornati
- [x] Test dei moduli toccati, clippy e fmt
- [x] install-test su debian-12 e alpine-3.22 verdi

---

## Ruling del piano

1. Ruling: Task 1 come cancello vero — il percorso di chiamata dipende da `CURL()` verso il servizio, mai provato su questo Asterisk per tempi, timeout, chiave e UTF-8 — costo: un task in più prima di costruire; se fallisce si torna al dialplan generato.
2. Ruling: riallineamento su `develop` con i pezzi 4 e 5 prima del Task 2 — migrazioni 16 e 17 e numerazione della 18, seed e controlli devono già esserci — costo: il piano aspetta i due merge dopo il Task 1.
3. Ruling: dominio (Task 3) da solo prima del parallelo — servizi e nome del chiamante ne usano le regole vere, e una normalizzazione scritta due volte è proprio il rischio del Review Focus 4 — costo: meno parallelismo all'inizio.
4. Ruling: Task 4 e Task 5 in parallelo con file separati; la decisione di rigenerare sta nel servizio (Task 4), la generazione nel Task 5 — il merge resta meccanico — costo: l'effetto combinato (rigenerazione che aggiunge il context) si prova solo nella 16t e nel test con il contatore.
5. Ruling: suite nuove (`contacts_rules`, `contacts_csv`, `contacts_store`, `contacts_api`, `contacts_lookup`, `contacts_dialplan`, `ui_contacts`, `render_contacts`) e solo test nuovi in fondo a `cdr_writer` e `ui_cdr` — le asserzioni esistenti restano la prova della compatibilità — costo: otto file di test in più.
6. Ruling: il listener e lo scrittore delle globali nello stesso modulo `contacts/lookup.rs`, agganciati in `lifecycle.rs` dal Task 2 — un solo posto conosce porta e chiave — costo: il Task 5 dipende dall'aggancio scelto nel Task 2.
7. Ruling: misura dei 50 ms della ricerca con 20 000 contatti nei test, con margine — il limite di §8.2 della spec regge la scelta di non avere un indice di testo — costo: un test più lento della suite.
8. Ruling: 16t dopo la «16o (fine)» e prima dei controlli finali, con interni 176-177 e DID propri — indipendente da TLS e provisioning — costo: numeri da verificare liberi.
9. Ruling: i `Gosub` nei rami di destinazione con la guardia `YGG_CNAM` si scrivono già in questo pezzo, anche se il listener ignora `d` — il pezzo 7 usa la destinazione vera senza spostare i `Gosub` né riscrivere gli snapshot del Task 5 — costo: snapshot con un `Gosub` per ramo.
10. Ruling: nessuna ondata finale di revisione pianificata in anticipo — si aggiunge come Task 9 solo se la revisione finale trova problemi, come nei pezzi 3-5 — costo nullo.
