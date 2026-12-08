# Contatti personali e legame utente-interno (Fase 3, pezzo 7) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** legame facoltativo uno a uno fra un utente del pannello e un interno, impostato dall'amministratore; contatti personali per ogni utente autenticato (stesso modello, regole e CSV della rubrica condivisa, collezione separata, solo sui propri dati) con la pagina «I miei contatti» e la REST `/{slug}/me`; nome del chiamante dai contatti personali dell'utente dell'interno chiamato, poi dalla rubrica condivisa, poi dal provider, con una sola `CURL()` per chiamata; pulizia dei dati degli utenti rimossi; audit senza contenuti; backup; TUI per il solo legame; migrazione del tenant 19; prova end-to-end 16u. Seed delle ACL invariato (8), nessun controllo nuovo in `check-security`.

**Architecture:**
- **Dominio** in `crates/yggdrasil-telephony/src/contacts/` (modulo del pezzo 6): `personal.rs` nuovo (costanti, `PersonalSettings`, `linked_user`, `link_user`, `unlink_user`, `purge_user_data`, `purge_orphans`, `PersonalRekey`), `store.rs` (costruttore `ContactStore::personal(db, owner)` con `owner` in ogni filtro e documento, `directory`), `extension.rs` (`Extension.user_id`), `migrations.rs` (19), `config_gen.rs` e `config_gen_contacts.rs` (condizione del context, `Gosub` nei rami di destinazione, guardia `YGG_CNAM`).
- **ACL** in `crates/yggdrasil-acl/src/permission.rs`: inventario `SelfRoute { route, reason }` sul modello di `PublicRoute`.
- **Server** in `crates/yggdrasil-server/src/`: modulo nuovo `personal/` (`mod.rs`, `rest.rs` per `/me`), `services/personal_contacts.rs`, `services/extensions.rs` (legame), `extensions.rs` (rotte del legame), `contacts/lookup.rs` (ramo personale), `services/settings.rs` (rekey esteso), `lifecycle.rs` e `nightly.rs` (pulizia), `login.rs` (atterraggio), `ui_auth.rs` (`UiAccess::TenantSelf`, `require_tenant_self`), `backup/catalog.rs`, `ui_personal_contacts.rs`, `ui_extensions.rs`, `tui_channel/`.
- **UI e TUI**: testi in `crates/yggdrasil-ui/src/personal_contacts.rs` (riusa `contacts.rs` del pezzo 6); gruppo «Personale» in `layout.rs::tenant_nav_groups`; nella TUI solo il campo del legame nel form dell'interno.

**Tech Stack:** Rust (Axum 0.8, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `insta`, Asterisk 22.11 della release (`func_curl`, `func_uri`), SIPp e python3 nei container della prova. Nessuna dipendenza nuova (il crate `csv` arriva con il pezzo 6).

**Spec:** `docs/superpowers/specs/2026-12-07-phase3-personal-contacts-design.md` (autorità). Se l'esecutore la sposta, aggiorna questo riferimento nello stesso commit. Dipende dalla spec, dal piano e dalle prove del pezzo 6: `docs/superpowers/specs/2026-12-07-phase3-contacts-design.md`, `docs/superpowers/plans/2026-12-07-phase3-contacts.md`, `docs/progress/tasks/2026-12-07-prova-rubrica.md` («Vincoli per i task successivi»).

## Global Constraints

- **Git**
  - Branch `feat/phase3-personal-contacts` da `develop` (`794d0bf`); spec e piano sono i primi commit. Prima del Task 1 il branch si riallinea su `develop` con i pezzi 4, 5 e 6 uniti: le migrazioni del tenant 16, 17 e 18, il seed 8, il modulo `Contacts`, `ContactStore`, il listener `contacts/lookup.rs` e la sezione 16t devono esserci, altrimenti il Task 1 non parte (la 19 deve seguire la 18).
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON come nella spec (`user_id`, `owner`, `caller_name`, `extension`, `settings`, `personal_hits`) e quelli del pezzo 6 (`ufficio`, `cellulare`, `casa`, `fax`, `altro`, `aggiungi`, `sostituisci`).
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
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC, `install.sh` e `pjsip.conf` non cambiano. Il listener interno resta solo su `127.0.0.1`.
- **Riservatezza (regola del pezzo):**
  - Nessuna rotta, server function, operazione della TUI o funzione di servizio prende in ingresso un proprietario: `owner` viene solo dalla sessione (`TenantUser` nella REST, `require_tenant_self` nella web).
  - Ogni accesso a `personal_contacts` passa da `ContactStore::personal(db, owner)` (con `owner` nel filtro) o da `PersonalRekey`/`purge_*` (sistema, senza restituire contenuti). Un `collection("personal_contacts")` scritto altrove è un errore: il Task 2 aggiunge un test che lo cerca nei sorgenti.
  - Un id di un contatto altrui risponde come un id inesistente (stesso stato, stesso corpo).
  - Nomi, numeri, email e note dei contatti mai in log, audit, eventi o messaggi d'errore; mai contatti personali nel registro chiamate né nella rubrica condivisa. Test con il log catturato nei Task 3 e 4.
  - La chiave del listener interno mai in log, file, risposte REST né HTML (regola del pezzo 6).
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI nel crate `yggdrasil-ui`; ogni messaggio che arriva al browser in `MANAGE_MESSAGES` (`crates/yggdrasil-ui/src/server/manage.rs`). Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Compatibilità:** con zero contatti condivisi e zero interni legati, o con `caller_name = "mai"`, `extensions.conf` resta identico byte per byte a quello del pezzo 6. Gli snapshot `insta` esistenti prima del pezzo 6 non cambiano; cambiano **solo** gli snapshot del pezzo 6 che mostrano il `Gosub` del nome (spostato nei rami di destinazione, spec §7.3): il Task 4 li elenca nel commit uno per uno, e ogni altro `.snap` modificato è un errore. Le asserzioni esistenti di `cdr_writer`, `cdr_export_api`, `ui_cdr`, `call_routes`, `extensions`, `contacts_api` e `contacts_lookup` non cambiano. Documenti di interni senza `user_id` si leggono come prima.
- **Valori**

  | Voce | Valore |
  |---|---|
  | legame | `extensions.user_id: Option<String>` (`_id` dell'utente), `serde(default, skip_serializing_if)`; indice unico parziale `{user_id: 1}` con `partialFilterExpression: {user_id: {$type: "string"}}`, nome `user_id_1`; uno a uno; postazioni (`hot_desk`) escluse |
  | collezioni nuove | `personal_contacts` (documento `Contact` del pezzo 6 + `owner`), `personal_settings` (`_id` = id utente, `caller_name: bool`, assente = `true`) |
  | indici | `personal_contacts`: `{owner: 1, numbers.key: 1}`, `{owner: 1, sort_key: 1, _id: 1}`; `extensions`: `user_id_1` |
  | limiti | `MAX_PERSONAL_CONTACTS = 2000` per utente; importazione 1 MiB (`MAX_PERSONAL_IMPORT_BYTES`) e 2000 righe; pagina 50; `q` 100 caratteri; 1000 id per cancellazione multipla; 100 errori riportati |
  | ordine del nome | personale dell'utente legato a `extension:N` (se esiste e con `caller_name: true`) → rubrica condivisa → provider; `caller_name` del tenant (`sempre`/`se_manca`/`mai`) vale per entrambe |
  | listener | `GET /cnam/{slug}?n=&c=&d=` del pezzo 6 invariato nella forma; ramo personale solo con `d=extension:N`; contatore nuovo `personal_hits`; 500 ms lato server per tutto |
  | dialplan | `Gosub(tenant-{slug}-cnam,s,1(<d>))` come primo passo della destinazione predefinita (dopo registrazione e `GotoIf` delle regole) e di ogni ramo `{posizione}` di `tenant-{slug}-in_{rotta}`; subroutine con la guardia `GotoIf($["${YGG_CNAM}" != ""]?out)` e `Set(YGG_CNAM=1)` prima di `CURLOPT(httpheader)`; context presente con almeno un contatto condiviso **o** un interno legato, e `caller_name` diverso da `mai` |
  | rigenerazione | a ogni legame, scollegamento e cancellazione di un interno legato; alla pulizia che toglie un legame; mai per i contatti personali |
  | REST personale | `GET /{t}/me`, `PUT /{t}/me/settings`, `/{t}/me/contacts` (`GET`, `POST`), `/{t}/me/contacts/{id}` (`GET`, `PUT`, `DELETE`), `POST /{t}/me/contacts/delete`, `POST /{t}/me/contacts/delete-all`, `GET /{t}/me/contacts/lookup`, `GET /{t}/me/contacts/export`, `POST /{t}/me/contacts/import`; tutte `SelfRoute` |
  | REST del legame | `GET /{t}/extensions/linkable-users` e `PUT /{t}/extensions/{n}/user` con `Extensions: Scrittura`; `GET /{t}/extensions/{n}` con `user` |
  | errori del legame | utente inesistente 422 `user_id`; utente legato altrove 409 con l'interno; postazione 422; interno inesistente 404 |
  | web | `UiAccess::TenantSelf`; pagine `/{tenant}/me/contacts`, `/{tenant}/me/contacts/new`, `/{tenant}/me/contacts/{id}`; gruppo «Personale» in fondo a `tenant_nav_groups`; atterraggio `/{t}/` con `Stato: Lettura`, altrimenti `/{t}/me/contacts`; CSV `contatti-personali-<AAAAMMGG>.csv` |
  | TUI | `Op::ExtensionLinkableUsers`, `Op::ExtensionLinkSet { number, user_id: Option<String> }` (`extension_linkable_users`, `extension_link_set`); nessuna operazione personale |
  | audit | `extension.user_link`, `extension.user_unlink`; `personal_contact.create`, `personal_contact.update`, `personal_contact.delete`, `personal_contacts.delete`, `personal_contacts.delete_all`, `personal_contacts.import`, `personal_contacts.export`, `personal_settings.update`; `personal_contacts.purge` (attore `sistema`) |
  | pulizia | `purge_orphans(db)` all'avvio dopo le migrazioni e in `nightly.rs` prima della rigenerazione; `purge_user_data(db, user_id)` per contatti, impostazioni e legame |
  | migrazioni | tenant 19 (up: indici; down: cancella `personal_contacts` e `personal_settings`, toglie `user_id_1` e `$unset` di `extensions.user_id`); seed delle ACL invariato (8); nessuna del controllo |
  | backup | `personal_contacts` e `personal_settings` in `TENANT_INCLUDED` |
  | `check-security` | nessun controllo nuovo |
  | prova | sezione `16u` subito dopo la 16t, su debian-12 e alpine-3.22; interni 178, 179, 180 (postazione), 181; ring group `rg16u`; rotte `ct16u`, `ct16u2`, `ct16u3`, DID `0612000178`-`0612000180`; utenti `pc178`, `pc179`; 23 casi |

## Ordine e parallelismo (nota per l'esecutore)

- **Nessun Task di prova preliminare** (spec §19): ogni comportamento di Asterisk che il pezzo usa è già provato dal Task 1 del pezzo 6 (`CURL()`, `CURLOPT`, intestazione `X-Ygg-Key`, accumulo delle intestazioni nel canale, nome prima di `Dial`/`Queue`, nome del provider alla prima apparizione). Le domande rimaste sono di codice; la 16u ripete i casi su Asterisk vero.
- Il **Task 1** (contratti: tipi, costanti, `SelfRoute`, `UiAccess::TenantSelf`, `Extension.user_id`, migrazione 19, catalogo del backup, stub dei servizi e dei router, cablaggio) viene da solo, dopo il riallineamento su `develop` con i pezzi 4-6.
- Il **Task 2** (dominio: archivio personale con il proprietario, legame, pulizia, rekey, `directory`) viene da solo: servizi e nome del chiamante ne usano le funzioni vere.
- Dopo il Task 2, **in parallelo** in worktree separati:
  - **Task 3** (servizi, REST `/me` e del legame, importazione ed esportazione personali, audit, pulizia all'avvio e di notte, atterraggio del login) — tocca solo `services/personal_contacts.rs`, `personal/rest.rs`, `services/extensions.rs` (funzioni del legame), `extensions.rs` (due rotte), `services/audit.rs` (costanti), `services/settings.rs` (rekey), `lifecycle.rs` (chiamata della pulizia), `nightly.rs`, `login.rs` e i suoi test;
  - **Task 4** (nome del chiamante e dialplan) — tocca solo `contacts/lookup.rs` (ramo personale), `config_gen_contacts.rs`, le righe del `Gosub` e della condizione in `config_gen.rs`, gli snapshot del pezzo 6 che mostrano il `Gosub` e i suoi test.
  `personal/mod.rs`, `tenant.rs`, `lib.rs` e le firme dei servizi le scrive il Task 1: gli altri cambiano solo i corpi delle funzioni assegnate. Le suite Mongo girano una alla volta, sotto lucchetto.
- Il **Task 5** (web) e il **Task 6** (TUI) dopo i Task 3 e 4, **in parallelo**. Il Task 5 scrive e committa per primi i testi condivisi e i tipi delle server function (Step 1); il Task 6 parte da quel commit.
- Il **Task 7** (prova end-to-end 16u e documenti) alla fine, da solo.

## Review Focus

1. **Nessun percorso verso i contatti altrui**: proprietario solo dalla sessione, `ContactStore::personal` con `owner` in ogni filtro, 404 identico per id altrui e inesistenti, nessuna rotta o operazione che prenda un utente, `SelfRoute` fissate da un test, nessun `collection("personal_contacts")` fuori dal dominio. Test nel Task 2 (`every_method_is_owner_scoped`, `no_raw_personal_collection_access`), Task 3 (`other_users_contact_is_404_like_missing`, `owner_in_body_or_query_is_ignored`, `self_routes_are_exactly_the_declared_ones`, `admin_cannot_reach_personal_contacts`), casi 5, 6 e 22.
2. **I contatti personali non escono**: mai nella rubrica condivisa, nel registro chiamate, nelle chiamate attive, nell'audit o nel log. Test nel Task 3 (`logs_and_audit_carry_no_contact_data`, `shared_contacts_never_see_personal`), Task 4 (`personal_name_never_in_cdr`), casi 6, 14 e 23.
3. **Il nome giusto all'interno giusto, con una sola `CURL()`**: `d` è la destinazione del ramo percorso; regole d'orario, ring group, code e IVR non usano i contatti personali; guardia `YGG_CNAM`. Test nel Task 4 (`gosub_in_every_destination_branch`, `one_lookup_per_call_path`, `personal_only_for_extension_destination`, `orphan_link_gives_no_personal_name`), casi 7-11.
4. **Configurazione stabile**: con zero contatti condivisi e zero legami, o con `mai`, `extensions.conf` identico al pezzo 6; i contatti personali non provocano rigenerazioni; snapshot cambiati solo quelli del `Gosub` del pezzo 6. Test nel Task 4 (`no_links_no_contacts_no_cnam`, `link_alone_enables_cnam`), Task 3 (`personal_writes_never_regenerate`), caso 13.
5. **Legame coerente e dati degli utenti rimossi cancellati**: uno a uno con indice unico, nessuna modifica esistente dell'interno che lo azzeri, postazioni escluse, pulizia di contatti, impostazioni e legame orfani. Test nel Task 2 (`link_is_one_to_one`, `existing_updates_keep_user_id`, `purge_orphans_removes_data_and_links`), Task 3 (`link_errors_404_409_422`, `startup_purges_orphans`), casi 3, 18 e 19.

---

### Task 1: Contratti — tipi, accesso personale, migrazione 19 e cablaggio

**Files:**
- Create: `crates/yggdrasil-telephony/src/contacts/personal.rs` (tipi e costanti veri, funzioni stub), `crates/yggdrasil-server/src/personal/mod.rs`, `crates/yggdrasil-server/src/personal/rest.rs` (stub), `crates/yggdrasil-server/src/services/personal_contacts.rs` (stub)
- Modify: `crates/yggdrasil-acl/src/permission.rs` (`SelfRoute`), `crates/yggdrasil-acl/src/lib.rs`, `crates/yggdrasil-telephony/src/contacts/mod.rs`, `crates/yggdrasil-telephony/src/contacts/store.rs` (firma `ContactStore::personal`, stub), `crates/yggdrasil-telephony/src/extension.rs` (`Extension.user_id`), `crates/yggdrasil-telephony/src/migrations.rs` (19), `crates/yggdrasil-server/src/backup/catalog.rs` (due collezioni incluse), `crates/yggdrasil-server/src/lib.rs` (router `/me` montato dietro `authenticate_tenant_user`), `crates/yggdrasil-server/src/ui_auth.rs` (`UiAccess::TenantSelf`, `require_tenant_self`, trattamento nella guardia e nella sonda), `crates/yggdrasil-server/src/services/extensions.rs` (firme `linkable_users`, `set_user_link`, stub), `crates/yggdrasil-server/src/extensions.rs` (due rotte stub dichiarate con `Extensions: Scrittura`)
- Test: `crates/yggdrasil-server/tests/self_routes.rs` (nuovo), `crates/yggdrasil-telephony/tests/personal_store.rs` (nuovo, Mongo), `crates/yggdrasil-server/tests/backup_mongo.rs`, `crates/yggdrasil-server/tests/ui_server_fn_access.rs`, unitari in `extension.rs` e `personal.rs`

**Interfaces:**
- Consumes: pezzo 6 (`ContactStore`, `Contact`, `ContactFields`, `ContactPatch`, `ContactMatch`, `ContactPage`, CSV, `LookupShared`), `TenantUser`, `tenant_principal`.
- Produces (in `yggdrasil_telephony::contacts::personal`):
  - costanti `PERSONAL_CONTACTS_COLLECTION = "personal_contacts"`, `PERSONAL_SETTINGS_COLLECTION = "personal_settings"`, `MAX_PERSONAL_CONTACTS: u64 = 2000`, `MAX_PERSONAL_IMPORT_BYTES = 1024 * 1024`, `MAX_PERSONAL_IMPORT_ROWS = 2000`;
  - `struct PersonalSettings { caller_name: bool }` (predefinito `true`), `struct LinkedExtension { number, display_name }`, `struct LinkableUser { id, username, display_name, extension: Option<String> }`, `enum LinkError { UnknownUser, AlreadyLinked { extension }, HotDesk, UnknownExtension }`, `struct PurgeReport { users: Vec<(String, u64)>, links_removed: u64 }`;
  - firme (stub): `linked_user(db, extension) -> Result<Option<String>>`, `extension_of(db, user_id) -> Result<Option<LinkedExtension>>`, `linkable_users(db) -> Result<Vec<LinkableUser>>`, `link_user(db, extension, Option<&str>) -> Result<(), LinkError>`, `load_personal_settings(db, user_id)`, `save_personal_settings(db, user_id, &PersonalSettings)`, `purge_user_data(db, user_id) -> Result<u64>`, `purge_orphans(db) -> Result<PurgeReport>`, `PersonalRekey::run(db, country)`;
  - in `store.rs`: `ContactStore::personal(db, owner: &str) -> ContactStore` e `ContactStore::directory(limit, q)` (stub).
- Produces (ACL e dati): `yggdrasil_acl::SelfRoute { route, reason }` con `inventory::collect!`; `Extension.user_id` con `serde(default, skip_serializing_if = "Option::is_none")`; migrazione 19 vera (Valori); `personal_contacts` e `personal_settings` in `TENANT_INCLUDED`.
- Produces (server): `UiAccess::TenantSelf` (utente autenticato del tenant, solo sui propri dati; distinto da `TenantSession` del logout) e `ui_auth::require_tenant_self(tenant) -> Result<(AppState, TenantContext, String /* user_id */), ServerFnError>`; `personal::rest::router(state)` con ogni rotta della spec §10 dichiarata come `SelfRoute` e handler 501; `services::personal_contacts` con le firme di `me`, `settings_set`, `list`, `get`, `create`, `update`, `delete`, `delete_many`, `delete_all`, `lookup`, `export_csv`, `import_csv` (stub), ognuna con `owner: &str` come parametro ricavato dal chiamante, mai da un input.

- [x] **Step 1: Scrivere i test falliti:** (`self_routes.rs`) `self_routes_are_exactly_the_declared_ones` (l'insieme della spec §10, ciascuna con un motivo non vuoto) e `self_routes_need_a_session` (401 senza cookie, anche con lo stub); (`personal_store.rs`) `migration_19_up_creates_indexes_and_down_drops_data`, `settings_absent_is_caller_name_true`; unitari `extension_without_user_id_round_trips` e `personal_settings_serde`; (`backup_mongo.rs`) `every_collection_is_classified_exactly_once` con le due collezioni; (`ui_server_fn_access.rs`) le voci `TenantSelf` rifiutate senza cookie e con la sessione di un altro tenant, accettate per un utente senza ruoli.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib contacts`, poi `… -p yggdrasil-acl --lib`, poi sotto lucchetto, una alla volta, `… -p yggdrasil-server --test self_routes`, `… -p yggdrasil-telephony --test personal_store`, `… -p yggdrasil-server --test backup_mongo`, `… --test ui_server_fn_access`. Atteso: FAIL.
- [x] **Step 3: Implementare** tipi, `SelfRoute`, `TenantSelf`, migrazione, catalogo, stub e cablaggio. Nessun comportamento visibile cambia.
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto `--test public_routes`, `--test ui_routes_declared`, `--test extensions` e `--test contacts_api`. Atteso: PASS, asserzioni esistenti invariate e nessun `.snap` modificato.
- [x] **Step 5: Commit** `feat: contratti dei contatti personali`.

### Task 2: Dominio — archivio personale, legame e pulizia

**Files:**
- Modify: `crates/yggdrasil-telephony/src/contacts/personal.rs`, `crates/yggdrasil-telephony/src/contacts/store.rs`
- Test: `crates/yggdrasil-telephony/tests/personal_store.rs` (Mongo), `crates/yggdrasil-telephony/tests/personal_sources.rs` (nuovo, senza Mongo)

**Interfaces:**
- Consumes: Task 1 (tipi, firme), pezzo 6 (`validate_contact`, `number_key`, `lookup_keys`, `caller_label`, CSV, `apply_import`).
- Produces: le funzioni del Task 1 vere secondo la spec §8, §9 e §15: ogni metodo di `ContactStore::personal` aggiunge `owner` a filtro, documento, conteggio del limite, duplicati e piano d'importazione (un ID non proprio è «ID sconosciuto»); `MAX_PERSONAL_CONTACTS` al posto di `MAX_CONTACTS` per il personale; `link_user` con l'indice unico (errore di chiave duplicata → `AlreadyLinked` con l'interno), postazioni rifiutate, utente verificato in `users`; `purge_user_data` e `purge_orphans` (proprietari di `personal_contacts` e `personal_settings` e `extensions.user_id` assenti da `users`); `PersonalRekey` a blocchi di 500 che scrive solo `numbers[].key`; `directory(limit, q)` in ordine `sort_key`.

- [x] **Step 1: Scrivere i test falliti:** (`personal_store.rs`) `every_method_is_owner_scoped` (due proprietari: `list`, `get`, `update`, `delete`, `delete_many`, `count`, `find_by_keys`, `duplicates`, `apply_import` e `directory` non vedono né toccano i dati dell'altro; un id altrui dà lo stesso esito di un id inesistente), `personal_and_shared_are_disjoint` (`ContactStore::shared` non vede i personali e viceversa), `personal_limit_is_per_user`, `import_unknown_or_foreign_id_is_the_same_error`, `link_is_one_to_one` (stesso utente su due interni: `AlreadyLinked`; scollegamento; nuovo legame), `link_rejects_hot_desk_unknown_user_and_extension`, `existing_updates_keep_user_id` (`update_extension`, `set_options`, `set_outbound_caller_id`, PIN e postazione dopo un legame: `user_id` resta), `linked_user_ignores_missing_user`, `purge_user_data_removes_contacts_settings_and_link`, `purge_orphans_removes_data_and_links` (con il rapporto), `personal_rekey_after_country_change`, `directory_is_sorted_and_limited`; (`personal_sources.rs`) `no_raw_personal_collection_access` (nei `src/` del workspace la stringa `personal_contacts` e la costante compaiono solo in `contacts/personal.rs`, `contacts/store.rs`, `migrations.rs` e `backup/catalog.rs`).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test personal_sources`, poi sotto lucchetto `… -p yggdrasil-telephony --test personal_store`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto `… -p yggdrasil-telephony --test contacts_store` (pezzo 6, invariato). Atteso: PASS.
- [x] **Step 5: Commit** `feat: dominio dei contatti personali e del legame con l'interno`.

### Task 3: Servizi, REST personale, legame, audit e pulizia (parallelo al Task 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/personal_contacts.rs`, `crates/yggdrasil-server/src/personal/rest.rs`, `crates/yggdrasil-server/src/services/extensions.rs` (`linkable_users`, `set_user_link`, `user` nel dettaglio), `crates/yggdrasil-server/src/extensions.rs` (rotte del legame), `crates/yggdrasil-server/src/services/audit.rs` (costanti), `crates/yggdrasil-server/src/services/settings.rs` (rekey esteso), `crates/yggdrasil-server/src/lifecycle.rs` (pulizia all'avvio), `crates/yggdrasil-server/src/nightly.rs` (pulizia prima della rigenerazione), `crates/yggdrasil-server/src/login.rs` (atterraggio)
- Create: `crates/yggdrasil-server/tests/personal_api.rs` (Mongo)
- Test: `crates/yggdrasil-server/tests/personal_api.rs`; `extensions.rs`, `login.rs`, `contacts_api.rs` e `ui_auth.rs` solo eseguiti, con test nuovi solo in fondo

**Interfaces:**
- Consumes: Task 2 (dominio), Task 1 (firme, `SelfRoute`, `TenantUser`).
- Produces:
  - i servizi del Task 1 veri con `owner` dal chiamante, audit (spec §13), 422 con `field` e `RowError`, `duplicates` solo fra i propri; nessuna rigenerazione nei servizi personali;
  - le rotte della spec §10 (corpo dell'importazione limitato a 1 MiB, 413 oltre, senza leggerlo tutto; `Content-Disposition` dell'esportazione);
  - legame: `GET /{t}/extensions/linkable-users`, `PUT /{t}/extensions/{n}/user` con gli errori dei Valori, audit e `regenerate_and_reload`; `user` nel dettaglio dell'interno; la cancellazione di un interno legato rigenera come oggi;
  - `purge_orphans` per ogni tenant attivo all'avvio (dopo le migrazioni, prima dell'apertura del listener) e di notte, con audit `personal_contacts.purge` e rigenerazione se ha tolto un legame;
  - atterraggio del login secondo `Stato: Lettura`.

- [x] **Step 1: Scrivere i test falliti** (`personal_api.rs`): `self_routes_work_without_any_module` (utente senza ruoli: 200), `other_users_contact_is_404_like_missing` (stesso stato e stesso corpo), `owner_in_body_or_query_is_ignored`, `admin_cannot_reach_personal_contacts` (tenant-admin, privacy-admin e un utente con breakglass vedono solo i propri), `shared_contacts_never_see_personal` (elenco, ricerca, esportazione e `lookup` della rubrica condivisa), `put_without_numbers_keeps_them`, `bulk_delete_counts_only_own`, `delete_all_only_own_and_audit`, `personal_import_limits_1_mib_and_2000`, `personal_export_filename_and_round_trip`, `lookup_is_personal_only`, `me_reports_extension_and_settings`, `personal_writes_never_regenerate` (contatore di rigenerazione del finto), `link_errors_404_409_422` (con 403 senza `Extensions: Scrittura`), `link_and_unlink_regenerate_and_audit`, `linkable_users_lists_minimal_fields`, `startup_purges_orphans` (utente tolto da `users`, poi la funzione d'avvio), `country_change_rekeys_personal_too`, `login_lands_on_my_contacts_without_stato`, `logs_and_audit_carry_no_contact_data` (log catturato), `tenant_isolation_of_me`.
- [x] **Step 2: Eseguire** sotto lucchetto `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test personal_api`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto, una alla volta, `--test extensions`, `--test login`, `--test contacts_api`, `--test ui_auth`, `--test self_routes` e `--test schedules`. Atteso: PASS, asserzioni esistenti invariate.
- [x] **Step 5: Commit** `feat: REST dei contatti personali e legame utente-interno`.

### Task 4: Nome del chiamante dai contatti personali (parallelo al Task 3)

**Files:**
- Modify: `crates/yggdrasil-server/src/contacts/lookup.rs` (ramo personale, `personal_hits`), `crates/yggdrasil-telephony/src/config_gen_contacts.rs` (guardia `YGG_CNAM`), `crates/yggdrasil-telephony/src/config_gen.rs` (solo la condizione del context in `load_tenant` e la posizione del `Gosub` in `inbound_trunk_context`), gli snapshot del pezzo 6 in `crates/yggdrasil-telephony/tests/snapshots/contacts_dialplan__*.snap` che mostrano il `Gosub`
- Test: `crates/yggdrasil-telephony/tests/contacts_dialplan.rs` (test nuovi in fondo; gli snapshot del `Gosub` aggiornati e elencati nel commit), `crates/yggdrasil-server/tests/contacts_lookup.rs` (test nuovi in fondo), `crates/yggdrasil-server/tests/cdr_writer.rs` (solo test nuovi in fondo)

**Interfaces:**
- Consumes: Task 2 (`linked_user`, `load_personal_settings`, `ContactStore::personal`), pezzo 6 (listener, `lookup_name`, `cnam_context`, prova 6 vincoli 1-5 e 13).
- Produces:
  - `lookup_name` con l'ordine della spec §7.1 e §7.2: con `d=extension:N` interno → utente esistente → scelta attiva → contatti personali; poi la rubrica condivisa; `caller_name` del tenant per entrambe; tutto sotto i 500 ms;
  - `cnam_context(slug)` con la guardia `YGG_CNAM` (spec §7.3), il resto come nella prova 6 vincolo 1;
  - `Gosub` come primo passo della destinazione predefinita e di ogni ramo delle regole, con la `d` di quel ramo;
  - la condizione del context: almeno un contatto condiviso o un interno legato, e `caller_name` diverso da `mai`.

- [x] **Step 1: Scrivere i test falliti:** (`contacts_dialplan.rs`) `no_links_no_contacts_no_cnam` (testo uguale a quello senza rubrica né legami), `link_alone_enables_cnam`, `mode_mai_ignores_links`, `gosub_in_every_destination_branch` (rotta con due regole d'orario verso interni diversi e una verso un ring group: ogni ramo ha il suo `Gosub` con la sua `d`, nessun `Gosub` prima dei `GotoIf` delle regole), `one_lookup_per_call_path` (in ogni ramo un solo `Gosub`), `cnam_subroutine_has_guard`; (`contacts_lookup.rs`) `personal_before_shared_before_provider`, `personal_only_for_extension_destination` (`ring_group:`, `queue:`, `ivr:` usano solo la condivisa), `personal_choice_off_uses_shared`, `orphan_link_gives_no_personal_name`, `unlinked_extension_uses_shared`, `se_manca_and_mai_apply_to_personal`, `personal_hits_counted`, `personal_lookup_within_500_ms` (Mongo lento simulato), `logs_never_carry_personal_data`; (`cdr_writer.rs`) `personal_name_never_in_cdr` (canale con il nome personale impostato dopo `ChannelCreated`: il record ha il nome del provider o quello condiviso, nessun id personale).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test contacts_dialplan`, poi sotto lucchetto, una alla volta, `… -p yggdrasil-server --test contacts_lookup`, `--test cdr_writer`. Atteso: FAIL.
- [x] **Step 3: Implementare.** Aggiornare con `cargo insta review` **solo** gli snapshot del pezzo 6 in cui cambia la posizione del `Gosub`; leggere ogni differenza: deve spostare il `Gosub` e aggiungere la guardia, nient'altro.
- [x] **Step 4: Eseguire** lo Step 2, poi `… -p yggdrasil-telephony --test config_gen`, `--test routing`, `--test call_apps_dialplan` e sotto lucchetto `… -p yggdrasil-server --test call_routes` e `--test cdr_export_api`. Atteso: PASS; `git status` mostra modificati solo gli snapshot del `Gosub` del pezzo 6.
- [x] **Step 5: Commit** `feat: nome del chiamante dai contatti personali dell'interno chiamato` (nel corpo l'elenco degli snapshot aggiornati e il perché).

### Task 5: Pannello web (parallelo al Task 6)

**Files:**
- Create: `crates/yggdrasil-ui/src/personal_contacts.rs` (testi), `crates/yggdrasil-ui/src/server/personal_contacts.rs` (server function e viste), `crates/yggdrasil-ui/src/pages/personal_contacts.rs`, `crates/yggdrasil-server/src/ui_personal_contacts.rs`, `crates/yggdrasil-server/tests/ui_personal_contacts.rs` (Mongo)
- Modify: `crates/yggdrasil-ui/src/lib.rs`, `crates/yggdrasil-ui/src/app.rs` (rotte), `crates/yggdrasil-ui/src/layout.rs` (gruppo «Personale» solo in `tenant_nav_groups`), `crates/yggdrasil-ui/src/pages/contacts.rs` (form del contatto riusabile con il percorso personale), `crates/yggdrasil-ui/src/pages/extensions.rs` («Utente collegato»), `crates/yggdrasil-ui/src/server/manage.rs` (`MANAGE_MESSAGES`), `crates/yggdrasil-server/src/ui_extensions.rs`, `crates/yggdrasil-server/src/ui_auth.rs` (`UI_PAGES`, `UI_SERVER_FNS`)
- Test: `crates/yggdrasil-server/tests/ui_personal_contacts.rs`, `ui_routes_declared.rs`, `ui_server_fn_access.rs`, `ui_manage_pages.rs`, `crates/yggdrasil-ui/tests/no_raw_controls.rs`, `crates/yggdrasil-ui/tests/security_text.rs`, `crates/yggdrasil-ui/tests/ssr.rs`

**Interfaces:**
- Consumes: Task 3 e 4 (servizi, viste), testi del pezzo 6 (`yggdrasil_ui::contacts`).
- Produces: in `yggdrasil_ui::personal_contacts` almeno `PAGE_TITLE = "I miei contatti"`, `NAV_GROUP = "Personale"`, `YOUR_EXTENSION`, `NO_EXTENSION`, `CALLER_NAME_SWITCH`, `CALLER_NAME_HELP`, `PRIVACY_NOTE`, `DELETE_ALL`, `DELETE_ALL_CONFIRM`, `LIMIT_REACHED`; in `yggdrasil_ui::extensions` `LINKED_USER`, `LINKED_USER_NONE`, `LINK_ALREADY_USED`, `LINK_HOT_DESK`. Tutti i messaggi che arrivano al browser in `MANAGE_MESSAGES`.

- [x] **Step 1: Scrivere e committare per primi** i testi di `yggdrasil-ui` e i tipi delle server function (commit `feat: testi condivisi dei contatti personali`): il Task 6 parte da qui.
- [x] **Step 2: Scrivere i test falliti:** (`ui_personal_contacts.rs`) pagina 200 per un utente senza ruoli con i testi attesi e senza dati di altri utenti; server function di creazione, cancellazione multipla, «cancella tutti», scelta personale e prova di un numero solo sui propri dati; id altrui come inesistente; form dell'interno con «Utente collegato» per `Extensions: Scrittura`, solo in lettura per `Lettura`; (`ssr.rs`) barra con il gruppo «Personale» per ogni sessione e solo quello per un utente senza ruoli; (`ui_server_fn_access.rs`) le voci nuove; (`security_text.rs`) ogni testo nuovo in `MANAGE_MESSAGES`.
- [x] **Step 3: Eseguire** sotto lucchetto `… --test ui_personal_contacts`, `--test ui_server_fn_access`, `--test ui_manage_pages`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test ui_routes_declared`, `… -p yggdrasil-ui --test no_raw_controls`, `… -p yggdrasil-ui --test security_text` e `… -p yggdrasil-ui --test ssr`. Atteso: FAIL.
- [x] **Step 4: Implementare** con Card, Switch, Tabs, Data Grid, Input, Textarea, Select, RadioGroup, Badge, Table, Button, Alert, AlertDialog e toast Sonner (spec §12), a tutta larghezza; caricamento del file con lo schema della rubrica condivisa.
- [x] **Step 5: Eseguire i test.** Atteso: PASS. Screenshot chiaro e scuro a 1440 e a 390 della pagina senza interno, con interno e contatti, del form, dell'anteprima d'importazione con errori e del form dell'interno con «Utente collegato»; guardati, correggere quello che si taglia o esce dalla scheda.
- [x] **Step 6: Commit** `feat: contatti personali nel pannello`.

### Task 6: TUI — legame nel form dell'interno (parallelo al Task 5, dopo il suo Step 1)

**Files:**
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `crates/yggdrasil-tui/src/ui/extensions.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`
- Test: `crates/yggdrasil-tui/tests/render_manage.rs` (test nuovi in fondo: form e dettaglio dell'interno con «Utente collegato»), `crates/yggdrasil-server/tests/tui_channel.rs` (Mongo)

**Interfaces:**
- Consumes: Task 3 (servizi del legame), Task 5 Step 1 (testi).
- Produces: `Op::ExtensionLinkableUsers`, `Op::ExtensionLinkSet { number, user_id: Option<String> }` con i nomi `extension_linkable_users` e `extension_link_set` in `Op::name`; il dettaglio dell'interno con l'utente legato.

- [x] **Step 1: Scrivere i test falliti:** render del form e del dettaglio dell'interno con l'utente legato e con «Nessuno»; in `tui_channel.rs` le due operazioni con gli stessi codici e messaggi della REST (404, 409, 422), rifiutate senza `Extensions: Scrittura`, e un'operazione `personal_contacts_list` che non esiste (errore di operazione sconosciuta).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-tui --test render_manage`, poi sotto lucchetto `… -p yggdrasil-server --test tui_channel`. Atteso: FAIL.
- [x] **Step 3: Implementare** con i testi di `yggdrasil-ui`.
- [x] **Step 4: Eseguire i test.** Atteso: PASS.
- [x] **Step 5: Commit** `feat: legame utente-interno nella TUI`.

### Task 7: Prova end-to-end 16u e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16u` subito dopo la 16t, prima dei controlli finali sui permessi dei file), `packaging/test/sipp/run.sh` se serve (UAS che registra il `From` della 16t, riusato), `README.md`, `packaging/README.md`, `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`
- Create: `packaging/test/sipp/contacts16u/` (CSV di prova: UTF-8 con BOM, con un ID di un contatto altrui, oltre 1 MiB generato al momento, oltre 2000 righe)

**Interfaces:**
- Consumes: tutto.
- Produces: la sezione 16u con i 23 casi della spec §18; interni 178-181, ring group `rg16u`, rotte `ct16u`, `ct16u2`, `ct16u3`, utenti `pc178` e `pc179` creati con `mongosh`, contatti, legami e file di prova ripuliti a fine sezione (numeri, DID, nomi e utenti verificati liberi rispetto a 16a-16t prima di scriverla).

- [x] **Step 1: Scrivere la sezione 16u**: preparazione (interni, ring group, rotte con la regola d'orario attivabile, utenti senza ruoli, SHA-256 di `extensions.conf` prima del primo legame con zero contatti condivisi) e i 23 casi; il caso 11 conta le richieste dai contatori della ricerca; il caso 19 toglie l'utente da `users` e riavvia il servizio; il caso 23 cerca nomi, numeri ed email dei contatti personali nei log del servizio, in `audit_log` e nel log di Asterisk.
- [ ] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [ ] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0, 16a-16u verdi.
- [ ] **Step 4: Lo stesso su `alpine-3.22`.** Atteso: exit 0, 16a-16u verdi.
- [ ] **Step 5: Eseguire i test per crate e per suite, uno alla volta** (mai l'intera workspace), più clippy e fmt. Atteso: 0 falliti, nessun container rimasto, nessun `.snap` modificato oltre a quelli del Task 4.
- [ ] **Step 6: Aggiornare README, `packaging/README.md`, roadmap, JOURNAL e STATE** con esiti, numero di verifiche per sistema, limiti reali (nome personale solo verso un interno come destinazione della rotta; il nome segue la chiamata; chi gestisce server, database e backup legge tutto; gestione utenti ancora in MongoDB) e i Ruling di questo piano.
- [ ] **Step 7: Commit** `test: prova end-to-end dei contatti personali`.

### Task 8: Riallineamento al nuovo processo di test (develop cad2d0a)

- [x] Merge del pezzo 6 riallineato e spostamento dei test nuovi in `tests/it/`
- [ ] Test dei crate toccati con `packaging/dev/test.sh`, clippy e fmt

### Task 9: Correzioni emerse scrivendo la 16u

- [x] Router completo dell'applicazione estratto da `main.rs` in una funzione della libreria, con un test che lo costruisce (oggi `GET /{tenant}/me/contacts` della REST e della pagina vanno in panic al merge: «Overlapping method route»)
- [x] Pagine «I miei contatti» spostate in `/{t}/admin/me/contacts` (pagine sotto `/admin`, REST fuori), con link, reindirizzamento del login, test, spec e 16u aggiornati
- [x] Legare un utente a un interno già legato a un altro utente risponde 409 e lascia il legame esistente (caso 3 della 16u), spec §8.2 allineata
- [x] Test dei moduli toccati con `packaging/dev/test.sh`, clippy e fmt
- [x] Commit

---

## Ruling del piano

1. Ruling: nessun task di prova preliminare — la prova del pezzo 6 copre ogni comportamento di Asterisk usato (spec §19) — costo: una differenza su Asterisk vero si scopre solo nella 16u.
2. Ruling: riallineamento su `develop` con i pezzi 4, 5 e 6 prima del Task 1 — servono migrazione 18, `ContactStore`, listener e sezione 16t — costo: il piano aspetta tre merge.
3. Ruling: dominio (Task 2) da solo prima del parallelo — il filtro per proprietario è il cuore della riservatezza e deve essere uno solo — costo: meno parallelismo all'inizio.
4. Ruling: Task 3 e Task 4 in parallelo con file separati; la rigenerazione del legame sta nel Task 3, la condizione del context nel Task 4 — il merge resta meccanico — costo: l'effetto combinato si prova nella 16u (caso 13) e nel test con il contatore.
5. Ruling: gli snapshot del pezzo 6 che mostrano il `Gosub` si aggiornano nel Task 4, uno per uno, con l'elenco nel commit; ogni altro `.snap` resta — lo spostamento è voluto (spec §7.3) — costo: una revisione attenta delle differenze.
6. Ruling: test d'origine `no_raw_personal_collection_access` sui sorgenti — un accesso diretto alla collezione fuori dal dominio è l'errore che i test di comportamento non vedono — costo: un test fragile ai rinomini, da aggiornare insieme.
7. Ruling: suite nuove (`self_routes`, `personal_store`, `personal_sources`, `personal_api`, `ui_personal_contacts`) e solo test nuovi in fondo alle suite esistenti — le asserzioni esistenti restano la prova della compatibilità — costo: cinque file di test in più.
8. Ruling: 16u subito dopo la 16t, con interni 178-181 e DID propri — usa la rubrica condivisa della 16t, non TLS né provisioning — costo: numeri da verificare liberi.
9. Ruling: nessuna ondata finale di revisione pianificata in anticipo — si aggiunge come Task 8 solo se la revisione finale trova problemi, come nei pezzi 3-6 — costo nullo.
