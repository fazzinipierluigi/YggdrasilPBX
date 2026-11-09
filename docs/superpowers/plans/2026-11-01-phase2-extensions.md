# Interni avanzati (Fase 2, pezzo 1) — piano di implementazione

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** classi di servizio, più dispositivi con numero unico (cellulare) e hot desking sugli interni di un tenant, da API, pannello web e TUI, con il percorso deciso dal dialplan generato.

**Architecture:** dominio in `yggdrasil-telephony` (entità e generazione della configurazione), logica condivisa in `yggdrasil-server/src/services/`, poi REST, server function della UI (`yggdrasil-ui/src/server/` + `yggdrasil-server/src/ui_*.rs`) e TUI (protocollo + dispatch sul canale locale) sopra gli stessi servizi. L'occupazione delle postazioni vive in AstDB (scritta dal dialplan, anche su richiesta via ARI) con uno specchio in MongoDB aggiornato dagli eventi ARI.

**Tech Stack:** Rust 2024, MongoDB, Asterisk 22 (PJSIP, dialplan, AstDB, ARI), Leptos 0.8 + rust-ui, ratatui, SIPp nei test di installazione.

**Spec:** `docs/superpowers/specs/2026-11-01-phase2-extensions-design.md`

## Global Constraints

- Il percorso delle chiamate è deciso dal dialplan generato; ARI osserva e, per l'hot desking, crea solo canali `Local` verso il context `ygg-astdb` che legge e scrive AstDB (spec, decisione 3, aggiornata il 2026-11-08: niente `/asterisk/variable`, che non scrive `DB()` senza `live_dangerously` e non lo legge; niente AMI, i cui permessi non si restringono).
- Campi nuovi facoltativi con default (`#[serde(default)]`): i documenti esistenti restano validi senza migrazione; interno senza classe = tutte le rotte.
- Valori fissati dalla spec: `max_devices` 1–5 (default 1); ritardo del cellulare 5–60 s; PIN 4–8 cifre; codici `*11` (accesso) e `*12` (uscita); blocco dopo 5 PIN sbagliati in 15 minuti per 15 minuti; chiavi AstDB `ygg/{slug}/hotdesk/{postazione}` = interno e `ygg/{slug}/at/{interno}` = postazione.
- PIN: mai in chiaro in MongoDB, `extensions.conf`, log, risposte API, UI o TUI; si conserva solo `SHA1("{slug}:{numero}:{pin}")` in esadecimale minuscolo, uguale a `${SHA1(...)}` di Asterisk.
- Regole: una postazione (`hot_desk = true`) ha `max_devices = 1`, nessun PIN, nessun cellulare, non accede ad altre postazioni; un interno con PIN non è postazione; un utente sta in una sola postazione; un nuovo accesso sposta l'utente o fa uscire il precedente occupante.
- Il cellulare squilla solo per chiamate rivolte all'interno (dirette o da rotta in entrata), mai dalle code; esce dal context della classe dell'interno, con il CallerID dell'interno.
- Permessi: classi con `Routes: Scrittura` (vedere: `Routes: Elenco`); campi nuovi dell'interno, PIN, accesso/uscita/liberazione dal pannello con `Extensions: Scrittura`.
- Nomi generati con le regole anti-collisione esistenti (`config_gen.rs`, intestazione): identificatori senza `-`, slug senza `_`; context nuovi `tenant-{slug}-cos_{classe}` e `tenant-{slug}-as_{interno}`.
- Nessun `unwrap`/`expect`/`panic!` nel codice di produzione; commenti, messaggi e testi in italiano con accenti corretti.
- UI con soli componenti rust-ui (guardia `no_raw_controls`), liste in `ListGrid` senza menu per riga, pagine di modifica con `EditPageHeader`, toast con `Toast`; test di rendering con `yggdrasil_ui::render::render_ssr`; nel server solo `ui::route_list()`.
- Dopo modifiche a `crates/yggdrasil-ui/` rilanciare `packaging/ui/build-site.sh` prima di `cargo test`/`clippy`; mai due cargo in parallelo; suite `cargo test --workspace` verde e `cargo clippy --workspace --all-targets -- -D warnings` pulito.
- Commit in italiano, nessun trailer né attribuzione; nessun push.

## Review Focus

1. Classe che cita una rotta poi cancellata: l'interno continua a funzionare con le rotte rimaste e la generazione salta la rotta con un `warn` — test in Task 2.
2. Cellulare non raggiungibile con la classe dell'interno: il cellulare non squilla, la generazione avvisa e la pagina dell'interno mostra l'avviso — test in Task 2 e Task 5.
3. Interno occupante cancellato (o postazione cancellata): l'occupazione viene liberata in AstDB e MongoDB e nessun `Dial` resta appeso a quell'endpoint — test in Task 3.
4. Accessi ravvicinati: X entra in A e poi in B; Y entra in A occupata da X → stato finale coerente in AstDB e MongoDB — test in Task 3.
5. PIN in uscita: nessuna risposta REST, server function, protocollo TUI o riga di log contiene il PIN o il suo hash — test in Task 3, Task 5 e Task 6.

---

### Task 1: Dominio — classi di servizio e campi nuovi dell'interno

**Files:**
- Create: `crates/yggdrasil-telephony/src/class_of_service.rs`, `crates/yggdrasil-telephony/tests/class_of_service.rs`
- Modify: `crates/yggdrasil-telephony/src/extension.rs`, `crates/yggdrasil-telephony/src/validation.rs`, `crates/yggdrasil-telephony/src/lib.rs`, `crates/yggdrasil-telephony/src/migrations.rs` (indice sul nome se serve), `crates/yggdrasil-telephony/src/error.rs`, test degli interni esistenti

**Interfaces:**
- Produces: `ClassOfService { name: String, description: Option<String>, allowed_routes: Vec<String>, created_at: DateTime }` nella collezione `classes_of_service` (`_id` = nome); `create_class_of_service`, `list_classes_of_service`, `find_class_of_service`, `update_class_of_service`, `delete_class_of_service` (rifiuta con `TelephonyError::ClassInUse(Vec<String>)`, numeri degli interni che la usano).
- Produces: in `Extension` i campi `class_of_service: Option<String>`, `max_devices: u8` (default 1), `mobile: Option<MobileForward>`, `hot_desk: bool` (default false), `pin_hash: Option<String>`, `occupant: Option<String>` (specchio, solo postazioni); `MobileForward { number: String, mode: MobileMode }`, `MobileMode::{Together, After { seconds: u8 }}` (serde `{"mode":"together"}` / `{"mode":"after","seconds":N}`).
- Produces: `pin_hash(slug: &str, number: &str, pin: &str) -> String`, `validate_pin(&str) -> Result<(), TelephonyError>`, `validate_extension_options(&Extension) -> Result<(), TelephonyError>` (regole della spec), aggiornamento dei campi con funzioni dedicate (`set_extension_options`, `set_extension_pin`, `clear_extension_pin`) — nomi finali nel report.

- [x] **Step 1: Test (falliscono):** CRUD classi (crea/legge/aggiorna/cancella, nome non valido rifiutato, cancellazione con interni → `ClassInUse` con l'elenco); documento interno della Fase 1 senza campi nuovi letto con i default (`max_devices = 1`, `hot_desk = false`, il resto `None`); `pin_hash("acme","100","1234")` = `sha1("acme:100:1234")` esadecimale minuscolo; `validate_pin` accetta `"1234"`/`"12345678"`, rifiuta `"123"`, `"123456789"`, `"12a4"`; `validate_extension_options` rifiuta `max_devices` 0 e 6, ritardo 4 e 61, postazione con PIN/cellulare/`max_devices` > 1, numero del cellulare non valido; `Extension` serializzato in JSON non contiene mai un campo `pin`.
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa** seguendo lo stile di `route.rs`/`extension.rs` (errori `TelephonyError`, validazione con le funzioni di `validation.rs`; il numero del cellulare con le regole dei numeri composti).
- [x] **Step 4:** `cargo test -p yggdrasil-telephony` + clippy → PASS.
- [x] **Step 5: Commit** `feat: classi di servizio e opzioni avanzate degli interni nel dominio telefonico`.

### Task 2: Generazione della configurazione

**Files:**
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs`, `crates/yggdrasil-telephony/tests/config_gen.rs`

**Interfaces:**
- Consumes: Task 1.
- Produces: dialplan e pjsip con: context `tenant-{slug}-cos_{classe}` (include il context interno del tenant e solo le rotte permesse) ed endpoint degli interni con classe su quel context; `max_contacts = max_devices`; context `tenant-{slug}-as_{interno}` per ogni interno con PIN; codici `*11`/`*12` nel context interno del tenant, usabili solo dalle postazioni; `Dial` degli interni che aggiunge la postazione da `ygg/{slug}/at/{interno}` e il cellulare (subito o dopo N secondi, via context della classe); eventi `UserEvent(YggHotDesk,action: login|logout|denied, desk: …, user: …)` e `UserEvent(YggStep,kind: hotdesk,desk: …,user: …)`; passaggio `ring` per il cellulare. Nomi dei context interni di supporto a scelta, scritti nel report.

- [x] **Step 1: Test (falliscono)**, sul testo generato: interno senza classe resta su `tenant-{slug}` con tutte le rotte; interno con classe → endpoint `context = tenant-acme-cos_base` e il context include solo le rotte permesse; classe che cita una rotta inesistente → rotta saltata con `warn`, il context esiste con le altre (Review Focus 1); `max_devices = 3` → `max_contacts = 3`; cellulare `Together` → un solo `Dial` con `PJSIP/acme-100` e il canale verso il cellulare nel context della classe; cellulare `After{seconds:20}` → cellulare dopo 20 s, telefoni subito; cellulare non raggiungibile da nessuna rotta della classe → nessun canale verso il cellulare e `warn` (Review Focus 2); le code non fanno squillare il cellulare dei membri; `extensions.conf` contiene l'hash del PIN e mai il PIN in chiaro; il dialplan di `*11` confronta `${SHA1(acme:${…}:${…})}`; postazione → context che fa `Goto` in `tenant-acme-as_${DB(ygg/acme/hotdesk/…)}` se occupata; contatore dei tentativi in AstDB con soglia 5 in 15 minuti e blocco di 15 minuti; due tenant con stesso numero restano isolati (anche le chiavi AstDB per slug); parametri dei `UserEvent` solo da valori validati.
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa.** Vincoli di sicurezza già nel file (`FILTER` sui dati del chiamante, nomi validati) valgono anche qui: il numero digitato dopo `*11` è filtrato a cifre.
- [x] **Step 4:** `cargo test -p yggdrasil-telephony` + clippy → PASS.
- [x] **Step 5: Commit** `feat: dialplan di classi di servizio, più dispositivi, cellulare e hot desking`.

### Task 3: Servizi, REST, AstDB via ARI e specchio delle postazioni

**Files:**
- Create: `crates/yggdrasil-server/src/services/classes.rs`, `crates/yggdrasil-server/src/services/hotdesk.rs`, test server (`crates/yggdrasil-server/tests/classes.rs`, `crates/yggdrasil-server/tests/hotdesk.rs`)
- Rifatto il 2026-11-08 (decisione dell'utente): via il crate `yggdrasil-ami`, `manager.conf` e le credenziali AMI; AstDB tramite canale `Local` creato via ARI verso il context generato `ygg-astdb` (`config_gen.rs`), esito con `UserEvent` correlato.
- Modify: `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs` (`manager.conf` con `enabled = no`: AMI spento; + test), `crates/yggdrasil-ari/` (`AstDbClient`, `originate`; + test), `crates/yggdrasil-telephony/src/config_gen.rs` (context `ygg-astdb`), collettore del registro chiamate e chiamate attive (ignorano i canali `ygg-astdb`), `crates/yggdrasil-server/src/services/extensions.rs`, `crates/yggdrasil-server/src/extensions.rs` (REST), router REST e dichiarazione dei permessi delle rotte, il consumatore degli eventi ARI (dove oggi arrivano i `ChannelUserevent` del registro chiamate), l'avvio del servizio (riallineamento)

**Interfaces:**
- Consumes: Task 1, Task 2.
- Produces: accesso ad AstDB con `get`, `put`, `del`, `tree` (stesse firme di prima, errore proprio) via ARI + `ygg-astdb`, con timeout e correlazione per identificativo; servizi `classes::{list, get, create, update, delete}`, `extensions::{set_options, set_pin, clear_pin}`, `hotdesk::{status(tenant) -> Vec<DeskStatus>, login(tenant, desk, user), logout(tenant, desk), on_event(...)}`, `reconcile_hotdesk(...)` all'avvio; REST sotto `/api/{tenant}/…` con i permessi della spec (nomi e percorsi nel report). Ogni modifica che cambia la configurazione rigenera come oggi.

- [x] **Step 1: Test (falliscono):** context `ygg-astdb` generato (chiavi forzate sotto `ygg/`, filtrate, non raggiungibile dagli endpoint); accesso ad AstDB contro un ARI finto (creazione del canale, `UserEvent` di risposta, timeout, risposta di un'altra richiesta ignorata); il collettore ignora i canali di `ygg-astdb`; REST classi con permessi (`Routes: Elenco` vede, `Scrittura` modifica, altrimenti 403 con il messaggio esistente); campi nuovi dell'interno e PIN con `Extensions: Scrittura`, validazione con messaggi in italiano, nessuna risposta contiene `pin` né `pin_hash` (Review Focus 5); `login` dal pannello: scrive `ygg/{slug}/hotdesk/{desk}` e `ygg/{slug}/at/{user}` via ARI e lo specchio in MongoDB; X da A a B → A libera, B occupata; Y entra in A occupata da X → X esce (Review Focus 4); cancellare l'interno occupante o la postazione libera AstDB e MongoDB (Review Focus 3); evento `YggHotDesk` da Asterisk aggiorna lo specchio; riallineamento all'avvio da AstDB; ARI non raggiungibile → errore chiaro, nessuno stato scritto a metà nello specchio.
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa.** Verifica il meccanismo contro un Asterisk 22 vero (container usa e getta): get/put/del/tree su `ygg/…`, nessun accesso fuori da `ygg/`.
- [x] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [x] **Step 5: Commit** `feat: API di classi di servizio, opzioni degli interni e postazioni condivise`.

### Task 4: Registro chiamate

**Files:**
- Modify: `crates/yggdrasil-server/src/cdr/collector.rs` (+ test), eventuali tipi in `crates/yggdrasil-telephony/src/cdr/`, `crates/yggdrasil-ui/src/server/cdr.rs` (`step_sentence`/`step_columns` per il nuovo passaggio, output dei passaggi esistenti invariato)

**Interfaces:**
- Consumes: eventi di Task 2.
- Produces: chiamata da postazione occupata → chiamante = occupante, passaggio `hotdesk` con postazione e occupante; squillo del cellulare = passaggio `ring` della stessa chiamata con il numero esterno (censurato come gli altri numeri esterni), nessun record separato per il canale `Local`.

- [x] **Step 1: Test (falliscono)** con sequenze di eventi ARI registrate/sintetiche come i test esistenti del collettore: chiamata da postazione occupata; chiamata all'interno con cellulare che risponde; con cellulare che non risponde e telefono che risponde; un solo record per chiamata; frase e colonne del passaggio `hotdesk`; censura del numero del cellulare senza `PersonalData`.
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa.**
- [x] **Step 4:** `cargo test --workspace` + clippy → PASS (TUI compresa: usa le stesse funzioni).
- [x] **Step 5: Commit** `feat: postazioni condivise e cellulare nel registro chiamate`.

### Task 5: Pannello web

**Files:**
- Create: `crates/yggdrasil-ui/src/pages/classes.rs`, `crates/yggdrasil-ui/src/server/classes.rs`, `crates/yggdrasil-server/src/ui_classes.rs`, test UI e server
- Modify: `crates/yggdrasil-ui/src/pages/extensions.rs`, `crates/yggdrasil-ui/src/server/extensions.rs` (input dei campi nuovi), `crates/yggdrasil-server/src/ui_extensions.rs`, `crates/yggdrasil-ui/src/layout.rs` (voce "Classi di servizio" nel gruppo Telefonia con il permesso `Routes: Elenco`; `tenant_nav` resta piatta), `crates/yggdrasil-ui/src/app.rs` (rotte), `crates/yggdrasil-server/src/ui_auth.rs` (pagine e server function con i permessi)

**Interfaces:**
- Consumes: servizi di Task 3, kit della UI (`ListGrid`, `RowEditButton`, `EditPageHeader`, `PageHeader`, `SelectField`, `CheckField`, `TextField`, `Toast`, `DeleteCard`, `EmptyState`).
- Produces: pagine `/{t}/admin/classes`, `/{t}/admin/classes/new`, `/{t}/admin/classes/{nome}`; nella pagina dell'interno la sezione "Dispositivi e reperibilità" (telefoni, cellulare con modalità e ritardo, classe di servizio, postazione condivisa, PIN impostabile e cancellabile senza mai mostrarlo) e, per le postazioni, lo stato con occupante, "Fai entrare…" e "Libera postazione"; per un interno con PIN, dove si trova.

- [x] **Step 1: Test (falliscono):** SSR delle pagine con `data-name` dei componenti; voce di menu solo con `Routes: Elenco`; scelta delle rotte permesse con componenti del registro (checkbox/switch con hidden input, nomi dei campi documentati); pagina dell'interno con la sezione nuova, avviso se il cellulare non è raggiungibile con la classe (Review Focus 2), campo PIN vuoto dopo il salvataggio e nessun hash nell'HTML (Review Focus 5); postazione occupata mostra l'occupante e i comandi solo con `Extensions: Scrittura`; test server delle server function con permessi e `assert_edit_page` per le pagine di modifica delle classi.
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa** con il kit; guardia `no_raw_controls` verde.
- [x] **Step 4:** build-site + `cargo test --workspace` + clippy → PASS; screenshot (chiaro/scuro, 1440/390) di lista e modifica classi e della pagina dell'interno e di una postazione, guardati e corretti; prova nel browser sulla demo: creare una classe, assegnarla, impostare PIN, far entrare e liberare una postazione, con i toast.
- [x] **Step 5: Commit** `feat: classi di servizio, dispositivi e postazioni condivise nel pannello web`.

### Task 6: TUI

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/classes.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `crates/yggdrasil-tui/src/ui/{extensions,shell,app,mod}.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`, test TUI (`crates/yggdrasil-tui/tests/render_manage.rs` e affini) e del canale

**Interfaces:**
- Consumes: le server function/servizi di Task 3 e Task 5 (la TUI chiama le stesse server function via protocollo, come per gli altri moduli).
- Produces: sezione "Classi di servizio" (lista, crea, modifica, cancella) con il permesso `Routes`; modulo dell'interno con i campi nuovi e PIN (mai visualizzato); per le postazioni stato, "Fai entrare" e "Libera"; righe entro 80 colonne.

- [x] **Step 1: Test (falliscono)** come quelli esistenti della TUI: render 80×24 delle viste nuove, voce di menu solo con il permesso, form dell'interno con i campi nuovi e validazione, richieste del protocollo con i nomi giusti, il PIN non compare in nessun frame né nel log del protocollo (Review Focus 5).
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa** seguendo i moduli esistenti (`queues.rs`, `outbound_routes.rs`).
- [x] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [x] **Step 5: Commit** `feat: classi di servizio, dispositivi e postazioni condivise nella TUI`.

### Task 7: Prova end-to-end, demo e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh`, `packaging/test/sipp/` (scenari nuovi), `packaging/dev/demo-provision.sh` (seed: una classe, un interno con due dispositivi e cellulare, una postazione e un interno con PIN), `packaging/README.md`, `docs/progress/{STATE,JOURNAL}.md`, `docs/roadmap.md`, spec (sezione "Scostamenti decisi in esecuzione")

- [ ] **Step 1: Scenari SIPp** contro l'Asterisk installato: chiamata verso un numero escluso dalla classe → rifiutata; due telefoni registrati sullo stesso interno → la chiamata li fa squillare entrambi; postazione: `*11` + numero + PIN (DTMF RFC 2833) → la chiamata all'interno squilla sulla postazione; `*12` → non più; PIN sbagliato 5 volte → blocco.
- [ ] **Step 2:** test di installazione explicit su debian-12 e alpine-3.22 → PASS.
- [ ] **Step 3:** demo aggiornata (`run-demo.sh seed`), screenshot finali guardati.
- [ ] **Step 4:** documenti (STATE: pezzo chiuso in attesa di merge; JOURNAL: decisioni, minori rinviati alla Fase 11; roadmap: Fase 2 in corso, pezzo 1).
- [ ] **Step 5: Commit** `test: prova end-to-end di classi di servizio, dispositivi e hot desking` e `docs: Fase 2, pezzo 1 (interni avanzati)`.
