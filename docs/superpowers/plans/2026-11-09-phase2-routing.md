# Instradamento (Fase 2, pezzo 2) — piano di implementazione

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** orari riusabili ispirati alle RRULE, rotte in entrata con regole ordinate (orario → destinazione), rotte in uscita con regole, gruppi di trunk, failover e scelta per costo, listini e limite di canali dei trunk; da REST, pannello web e TUI, con il percorso nel registro chiamate.

**Architecture:** dominio in `yggdrasil-telephony` (orari con valutatore, rotte, trunk, generazione della configurazione); la decisione a runtime resta nel dialplan generato (subroutine per orario con `GotoIfTime` nativo più date espanse su un orizzonte, failover con `DIALSTATUS`, ordine per costo precalcolato, limite con `GROUP`); `yggdrasil` rigenera ogni notte per spostare l'orizzonte. Servizi in `yggdrasil-server/src/services/`, poi REST, server function della UI e TUI sopra gli stessi servizi.

**Tech Stack:** Rust 2024, MongoDB, Asterisk 22 (dialplan, PJSIP, ARI), `jiff` (fusi orari, già nel workspace), Leptos 0.8 + rust-ui (`drag_and_drop` dal registro), ratatui, SIPp nei test di installazione.

**Spec:** `docs/superpowers/specs/2026-11-09-phase2-routing-design.md`

## Global Constraints

- Decisione a runtime sempre nel dialplan generato: nessuna chiamata dipende da `yggdrasil` acceso (spec, anti-obiettivi).
- Orizzonte delle date espanse ≥ 400 giorni; rigenerazione ogni notte, all'avvio e a ogni modifica.
- Fuso orario per tenant, IANA, default `Europe/Rome`; regole valutate nell'ora locale del tenant con l'ora legale.
- Una sola funzione Rust decide se un orario corrisponde (anteprima, test) e una sola produce il dialplan; un test le confronta su molti istanti.
- Regole ordinate: vince la prima che corrisponde (in entrata: orario → destinazione, più «altrimenti» obbligatoria; in uscita: condizioni in AND → gruppo di trunk, più gruppo «altrimenti» obbligatorio con almeno un trunk).
- Strategie del gruppo: `ordered` | `cost`; costo = prezzo al minuto, poi scatto, poi ordine dell'elenco; prefisso più lungo sul numero dopo `strip`/`prepend`; senza listino o senza riga corrispondente costo 0; importi interi in decimillesimi.
- Failover solo se il trunk non ha portato la chiamata (non disponibile, congestione, limite di canali); mai su occupato, nessuna risposta, annullata.
- Limite di canali per trunk facoltativo, conta entrata + uscita; in uscita → trunk successivo; in entrata → rifiutata come occupato.
- Documenti esistenti validi o migrati (versione nuova in `TELEPHONY_MIGRATIONS`): rotta in uscita esistente → nessuna regola, «altrimenti» = `[trunk]`, `ordered`; rotta in entrata esistente → nessuna regola.
- Riferimenti spariti (orario, trunk, destinazione cancellati): elemento saltato con `warn` in generazione, mai una chiamata senza instradamento; riferimenti circolari fra orari rifiutati in scrittura.
- Permessi: orari e regole delle rotte con `Routes` (Elenco vede, Scrittura modifica); listini e limite con `Trunks`; fuso orario con il permesso attuale delle impostazioni del tenant.
- Nomi generati con le regole anti-collisione di `config_gen.rs` (identificatori senza `-`, slug senza `_`); context nuovo per orario `tenant-{slug}-sch_{nome}`.
- UI solo con componenti del registro rust-ui (guardia `no_raw_controls`), `drag_and_drop` installato con `packaging/ui/rust-ui-add.sh`; liste in `ListGrid`, `EditPageHeader`, `Toast`; layout a tutta larghezza; screenshot chiaro/scuro a 1440 e 390 guardati.
- Dopo modifiche a `crates/yggdrasil-ui/` rilanciare `packaging/ui/build-site.sh` prima di cargo; mai due cargo in parallelo; suite `cargo test --workspace` verde e `cargo clippy --workspace --all-targets -- -D warnings` pulito.
- Nessun `unwrap`/`expect`/`panic!` nel codice di produzione; testi in italiano con accenti; commit in italiano senza trailer né attribuzione; nessun push.

## Review Focus

1. Giorno del cambio d'ora (ultima domenica di marzo e di ottobre, `Europe/Rome`): una fascia 02:00–03:00 o 08:00–18:00 dà lo stesso esito nel valutatore e nel dialplan — test in Task 1 e Task 3.
2. `yggdrasil` fermo oltre l'orizzonte: le regole espanse smettono di corrispondere (la chiamata passa alla regola successiva o ad «altrimenti», mai bloccata) e all'avvio un `warn` segnala l'orizzonte scaduto — test in Task 3.
3. Riferimenti spariti: orario cancellato usato da una regola, trunk cancellato in un gruppo, destinazione cancellata → regola o trunk saltati con `warn`, la chiamata segue il resto — test in Task 3 e Task 4.
4. Costi pari o assenti, numero che non corrisponde a nessun prefisso, prefissi annidati (`39`, `393`, `3933`) → ordine deterministico secondo i Global Constraints — test in Task 4.
5. Riordino concorrente di regole dal pannello e dalla TUI: l'ordine salvato è quello dell'ultima scrittura completa, mai un misto, e il riordino è rifiutato se l'elenco inviato non contiene esattamente le regole esistenti — test in Task 5.

---

### Task 1: Dominio — orari, valutatore e fuso del tenant

**Files:**
- Create: `crates/yggdrasil-telephony/src/schedule.rs`, `crates/yggdrasil-telephony/tests/schedule.rs`
- Modify: `crates/yggdrasil-telephony/src/lib.rs`, `crates/yggdrasil-telephony/src/settings.rs` (campo `timezone`), `crates/yggdrasil-telephony/src/migrations.rs` (indici), `crates/yggdrasil-telephony/Cargo.toml` (`jiff` dal workspace)

**Interfaces:**
- Produces: `Schedule {name, description, rules: Vec<ScheduleRule>, created_at}` in collezione `schedules`; `ScheduleRule {exclude: bool, times: Vec<TimeRange>, weekdays: Vec<WeekdaySpec{ordinal: Option<i8>, day}>, monthdays: Vec<i8>, months: Vec<u8>, date_range: Option<DateRange{from: MonthDay|Date, to}>, dates: Vec<DateSpec{year: Option<i16>, month, day}>, easter_offsets: Vec<i16>, schedule_ref: Option<String>}`; CRUD `create/find/list/update/delete_schedule`, `schedules_using(db, name)`, errore `ScheduleInUse(Vec<String>)` e `ScheduleCycle(Vec<String>)`; `schedule_matches(name, all: &HashMap<String, Schedule>, at: jiff::Zoned) -> bool`; `easter(year) -> jiff::civil::Date`; `italian_holidays() -> Vec<ScheduleRule>`; `TenantSettings.timezone: String` (default `Europe/Rome`, validato con `jiff::tz::TimeZone::get`).

- [x] **Step 1: Test (falliscono):** CRUD e validazione (nome, fasce `HH:MM` con inizio < fine, ordinali −5..5 esclusi 0, giorni del mese −31..31 esclusi 0, mesi 1–12, date valide, `easter_offsets` −100..100); riferimento circolare A→B→A rifiutato con `ScheduleCycle`; cancellare un orario usato da un altro → `ScheduleInUse`; `easter(2026) = 2026-04-05`, `easter(2027) = 2027-03-28`, `easter(2030) = 2030-04-21`; `italian_holidays()` corrisponde il 2026-10-04, 2026-04-06 (Pasquetta), 2026-12-25, non il 2026-04-07; «Ufficio» lun–ven 09:00–13:00 e 14:00–18:00 tranne «Festività»: corrisponde mar 2026-11-10 10:00, non alle 13:30, non sab, non il 2026-12-08; «2MO» corrisponde 2026-11-09 e non 2026-11-02; giorno del mese −1 corrisponde 2026-02-28; intervallo «01-07 → 31-08» ogni anno corrisponde 2027-08-15; data con anno 2027 non corrisponde nel 2028; giorno del cambio d'ora 2026-03-29 e 2026-10-25 in `Europe/Rome` (Review Focus 1); `TenantSettings` senza `timezone` letto come `Europe/Rome`, fuso inesistente rifiutato.
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa** con `jiff` (calcolo di Pasqua con l'algoritmo gregoriano anonimo; fascia che passa la mezzanotte spezzata sui due giorni; uno schedule senza regole di inclusione non corrisponde mai).
- [x] **Step 4:** `cargo test -p yggdrasil-telephony` + clippy → PASS.
- [x] **Step 5: Commit** `feat: orari con regole ispirate alle RRULE e fuso orario del tenant`.

### Task 2: Dominio — regole delle rotte, gruppi di trunk, listini e limite

**Files:**
- Modify: `crates/yggdrasil-telephony/src/route.rs`, `crates/yggdrasil-telephony/src/trunk.rs`, `crates/yggdrasil-telephony/src/migrations.rs`, `crates/yggdrasil-telephony/src/config_gen.rs` (solo `mobile_reach`/`route_check` per i gruppi), test in `crates/yggdrasil-telephony/tests/`

**Interfaces:**
- Consumes: Task 1 (`Schedule`, nomi).
- Produces: `InboundRoute.rules: Vec<InboundRule{schedule: String, destination: Destination}>` (`destination` resta «altrimenti»); `OutboundRoute.rules: Vec<OutboundRule{conditions: OutboundConditions{schedule: Option<String>, classes: Vec<String>, extensions: Vec<String>, prefixes: Vec<String>}, group: TrunkGroup}>` e `OutboundRoute.fallback: TrunkGroup` al posto di `trunk`; `TrunkGroup{trunks: Vec<String>, strategy: TrunkStrategy::{Ordered, Cost}}`; `Trunk.tariff: Vec<TariffLine{prefix: String, per_minute: u32, setup: u32}>` (decimillesimi), `Trunk.max_channels: Option<u32>`; `set_inbound_rules`, `set_outbound_rules`, `set_trunk_tariff`, `set_trunk_limit`; `reorder_*` che accetta solo una permutazione esatta delle regole esistenti; `trunk_cost(trunk, number) -> (u32, u32)`; `order_by_cost(group, trunks, number) -> Vec<String>`; migrazione nuova di telefonia.

- [x] **Step 1: Test (falliscono):** migrazione: documento di rotta in uscita della Fase 1 con `trunk: "prov"` → `fallback {trunks: ["prov"], strategy: ordered}`, `rules: []`, idempotente; rotta in entrata della Fase 1 letta con `rules: []`; validazione: gruppo «altrimenti» vuoto rifiutato, trunk inesistente rifiutato, orario inesistente rifiutato, prefissi solo cifre, `per_minute`/`setup` ≤ 10_000_000, `max_channels` 1–1000; riordino con un elenco che non è una permutazione esatta → rifiutato (Review Focus 5); `trunk_cost` con prefissi `39`, `393`, `3933` sceglie il più lungo, numero senza riga → `(0, 0)`, trunk senza listino → `(0, 0)`; `order_by_cost` a parità usa l'ordine dell'elenco (Review Focus 4); `mobile_reach` del pezzo 1 vede raggiungibile un cellulare se un trunk utilizzabile c'è in una regola o in «altrimenti».
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa** seguendo `route.rs` (errori `TelephonyError`, controlli di esistenza prima della scrittura) e aggiorna i chiamanti esistenti di `OutboundRoute.trunk` perché il workspace compili (comportamento invariato: «altrimenti» con un solo trunk).
- [x] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [x] **Step 5: Commit** `feat: regole delle rotte, gruppi di trunk, listini e limite di canali nel dominio`.

### Task 3: Generazione — orari ed entrata, rigenerazione notturna

**Files:**
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs`, `crates/yggdrasil-telephony/tests/config_gen.rs`, avvio del servizio in `crates/yggdrasil-server/src/` (attività notturna di rigenerazione, dove oggi si rigenera all'avvio)

**Interfaces:**
- Consumes: Task 1 (`schedule_matches`, `Schedule`, `TenantSettings.timezone`), Task 2 (`InboundRule`).
- Produces: subroutine `[tenant-{slug}-sch_{nome}]` che imposta `YGG_SCH=1|0` e fa `Return`; `fn schedule_dialplan(slug, schedule, all, tz, from: jiff::civil::Date, days: u32) -> String`; costante `SCHEDULE_HORIZON_DAYS: u32 = 400`; in `from-trunk-…` per ogni rotta con regole: `Gosub` per regola in ordine, `UserEvent(YggStep,kind: schedule,schedule: {nome}|,matched: 1|0,…)` e `Goto` alla destinazione, poi «altrimenti»; rigenerazione notturna nel server (ogni giorno alle 03:00 ora del server, più all'avvio).

- [x] **Step 1: Test (falliscono):** testo generato con `GotoIfTime` nativo per fasce e giorni della settimana con il fuso del tenant; ordinali, anni, intervalli, date e Pasqua espansi in date concrete da `from` per `SCHEDULE_HORIZON_DAYS` giorni, nessuna data oltre; esclusione e riferimento a un altro orario resi come `Gosub` al suo context; **confronto incrociato**: per 2 000 istanti pseudo-casuali sull'orizzonte (cambio d'ora compresi, Review Focus 1) una funzione di test che interpreta il testo generato dà lo stesso esito di `schedule_matches`; regola che cita un orario cancellato o una destinazione cancellata → saltata con `warn`, «altrimenti» presente (Review Focus 3); rotta in entrata senza regole → testo identico alla Fase 1; nomi nei context solo da valori validati; due tenant con lo stesso nome di orario restano separati; all'avvio, con l'ultima generazione più vecchia dell'orizzonte, `warn` (Review Focus 2).
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa.** Prima verifica su Asterisk 22.11 (container usa e getta, come nei pezzi precedenti) la sintassi di `GotoIfTime` con il fuso e il confronto dell'anno via `STRFTIME(${EPOCH},{tz},%Y%m%d)`; registra la prova nel report.
- [x] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [x] **Step 5: Commit** `feat: orari e regole delle rotte in entrata nel dialplan, rigenerazione notturna`.

### Task 4: Generazione — uscita con regole, failover, costo e limite di canali

**Files:**
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs`, `crates/yggdrasil-telephony/tests/config_gen.rs`

**Interfaces:**
- Consumes: Task 2 (`OutboundRule`, `TrunkGroup`, `order_by_cost`, `Trunk.tariff`, `max_channels`), Task 3 (subroutine degli orari).
- Produces: per ogni rotta in uscita un dialplan che valuta le regole in ordine (orario via `Gosub`, chiamante via `CHANNEL(endpoint)` / classe, prefisso via pattern), poi prova i trunk del gruppo: per `cost` un ramo per prefisso rilevante con l'ordine già calcolato; per ogni tentativo `GROUP({slug}_{trunk})`, salto se `GROUP_COUNT` ≥ `max_channels`; dopo `Dial` prosegue solo con `DIALSTATUS` in `CHANUNAVAIL|CONGESTION` (più il limite); `UserEvent(YggStep,kind: trunk_try,trunk: {t},status: {DIALSTATUS})`; in entrata, con `max_channels`, `GROUP` sul trunk e `Busy()` oltre il limite con `UserEvent(YggStep,kind: trunk_full,…)`.

- [ ] **Step 1: Test (falliscono):** rotta della Fase 1 migrata → testo equivalente a prima (un solo trunk, nessun ramo di regole); regola con orario, con classe, con interni, con prefisso: rami nell'ordine; gruppo `ordered` di due trunk: il secondo `Dial` solo dopo `CHANUNAVAIL`/`CONGESTION`, mai dopo `BUSY`/`NOANSWER`/`CANCEL`; gruppo `cost` con listini `39`→10, `393`→50 su A e `39`→20 su B: numero `3933…` prova B poi A, numero `39 2…` prova A poi B, numero `44…` ordine dell'elenco (Review Focus 4); trunk con `max_channels` → `GROUP`/`GROUP_COUNT` e salto al successivo; entrata oltre il limite → `Busy()`; trunk cancellato o IP non approvato tolto dal gruppo con `warn`, regola vuota saltata, «altrimenti» vuoto → `Congestion()` con `warn` (Review Focus 3); nessuna fuga fra tenant nei nomi di `GROUP`.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa;** verifica su Asterisk 22.11 usa e getta `GROUP_COUNT` e i valori di `DIALSTATUS` con un trunk irraggiungibile, e registra la prova nel report.
- [ ] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [ ] **Step 5: Commit** `feat: regole, failover, costo e limite di canali delle rotte in uscita nel dialplan`.

### Task 5: Servizi e REST

**Files:**
- Create: `crates/yggdrasil-server/src/services/schedules.rs`, REST degli orari (accanto a quelle delle rotte), `crates/yggdrasil-server/tests/schedules.rs`, `crates/yggdrasil-server/tests/routing_rules.rs`
- Modify: `crates/yggdrasil-server/src/services/{routes,trunks}.rs`, REST di rotte, trunk e impostazioni, dichiarazione dei permessi delle rotte

**Interfaces:**
- Consumes: Task 1–4.
- Produces: servizi `schedules::{list, get, create, update, delete, preview(tenant, name, days) -> Vec<(jiff::civil::Date, Vec<TimeRange>)>, create_italian_holidays(tenant, name)}`; `routes::{set_inbound_rules, reorder_inbound_rules, set_outbound_rules, reorder_outbound_rules}`; `trunks::{set_tariff, set_limit}`; impostazione `timezone`; REST sotto `/{tenant}/…` con i permessi dei Global Constraints (percorsi nel report). Ogni modifica rigenera come oggi.

- [ ] **Step 1: Test (falliscono):** permessi (Elenco vede, Scrittura modifica, altrimenti 403; listini con `Trunks`); validazione con messaggi in italiano; `preview` di «Ufficio» per 7 giorni dal 2026-11-09 dà lun–ven con le due fasce; «Crea festività italiane» crea l'orario e rifiuta un nome già usato; cancellare un orario in uso → 409 con l'elenco degli utilizzatori; riordino concorrente: due richieste con permutazioni diverse → l'ordine finale è una delle due, intera (Review Focus 5); riordino con elenco incompleto → 422; cambio del fuso del tenant rigenera; isolamento fra tenant.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa** seguendo `services/routes.rs` e `services/classes.rs`.
- [ ] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [ ] **Step 5: Commit** `feat: API di orari, regole delle rotte, listini e limite dei trunk`.

### Task 6: Registro chiamate

**Files:**
- Modify: `crates/yggdrasil-server/src/cdr/collector.rs` (+ test e fixture), eventuali tipi in `crates/yggdrasil-telephony/src/cdr/`, `crates/yggdrasil-ui/src/server/cdr.rs` (`step_sentence`/`step_columns`)

**Interfaces:**
- Consumes: Task 3 e 4 (`YggStep` `schedule`, `trunk_try`, `trunk_full`).
- Produces: passaggi nuovi nel percorso («Orario Ufficio: sì → coda vendite», «Altrimenti → interno 100», «Trunk A non disponibile → trunk B», «Trunk A pieno: rifiutata come occupato»); output dei passaggi esistenti invariato.

- [ ] **Step 1: Test (falliscono)** con fixture vere registrate su Asterisk 22 (come nel pezzo 1): chiamata in entrata decisa dall'orario e da «altrimenti»; uscita con failover dal primo al secondo trunk, un solo record; entrata oltre il limite → esito occupato con il passaggio; frasi e colonne dei passaggi nuovi.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa.**
- [ ] **Step 4:** build-site + `cargo test --workspace` + clippy → PASS.
- [ ] **Step 5: Commit** `feat: orari, failover e limite di canali nel registro chiamate`.

### Task 7: Pannello web

**Files:**
- Create: pagine degli orari in `crates/yggdrasil-ui/src/pages/`, server function in `crates/yggdrasil-ui/src/server/` e `crates/yggdrasil-server/src/ui_*.rs`, test UI e server
- Modify: pagine di rotte in entrata, rotte in uscita, trunk, impostazioni; navigazione; `crates/yggdrasil-ui/rust-ui.lock` (`drag_and_drop` via `packaging/ui/rust-ui-add.sh`); `packaging/dev/ui-screenshots.mjs`

**Interfaces:**
- Consumes: Task 5 (servizi), Task 1 (`ScheduleRule`).
- Produces: voce «Orari» nel gruppo Telefonia (con `Routes: Elenco`); pagine elenco/crea/modifica orario con editor delle regole, anteprima dei prossimi 14 giorni e «Crea festività italiane»; regole nelle pagine delle rotte con trascinamento (`drag_and_drop`) e salvataggio dell'ordine; listino e limite nella pagina del trunk; fuso orario nelle impostazioni.

- [ ] **Step 1: Test (falliscono):** SSR con `data-name` dei componenti; guardia `no_raw_controls` verde; voce di menu solo con `Routes: Elenco`; `assert_edit_page` per orario, rotta in entrata e in uscita; editor delle regole con nomi dei campi documentati; regola che cita un orario cancellato segnalata; listino visibile solo con `Trunks: Lettura`; server function con permessi.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa** con il kit; il trascinamento salva l'ordine con la funzione di riordino del Task 5.
- [ ] **Step 4:** build-site + `cargo test --workspace` + clippy → PASS; screenshot (chiaro/scuro, 1440/390) di elenco e modifica orario, rotte con regole, trunk con listino, guardati e corretti; prova nella demo: creare «Ufficio» e le festività, collegarli a una rotta in entrata, riordinare trascinando, impostare un listino, con i toast.
- [ ] **Step 5: Commit** `feat: orari, regole delle rotte, listini e limite nel pannello web`.

### Task 8: TUI

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/schedules.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`, moduli TUI di rotte, trunk e impostazioni, test di render

**Interfaces:**
- Consumes: Task 7 (server function, costanti e helper condivisi in `yggdrasil_ui`).
- Produces: `Op` nuove con lo stesso nome delle server function; sezione «Orari» con elenco, dettaglio (anteprima 14 giorni), crea, modifica, elimina, festività; regole delle rotte con riordino Shift+↑/Shift+↓; listino e limite del trunk; fuso orario.

- [ ] **Step 1: Test (falliscono):** render 80×24 delle viste nuove, voce di menu solo con il permesso, riordino con i tasti che invia la permutazione intera, richieste del protocollo con i nomi giusti, permessi e isolamento nel test del canale.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa** seguendo `ui/classes.rs` e `ui/queues.rs`; testi e regole condivisi con la web (stesso schema del pezzo 1).
- [ ] **Step 4:** `cargo test --workspace` + clippy → PASS; prova nella demo con frame testuali.
- [ ] **Step 5: Commit** `feat: orari, regole delle rotte, listini e limite nella TUI`.

### Task 9: Prova end-to-end, demo e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh`, `packaging/test/sipp/` (scenari nuovi), `packaging/dev/demo-provision.sh` (seed: orario «Ufficio», festività italiane, rotta in entrata con regola, rotta in uscita con due trunk e listini), `packaging/README.md`, `docs/progress/{STATE,JOURNAL}.md`, `docs/roadmap.md`, spec (sezione «Scostamenti decisi in esecuzione»)

- [ ] **Step 1: Scenari SIPp** (sezione nuova del test di installazione): chiamata in entrata che cambia destinazione secondo l'orario (fuso del tenant scelto per far cadere l'istante dentro o fuori); failover dal primo trunk non disponibile al secondo; scelta del trunk più economico per prefisso; limite di canali (uscita → trunk successivo, entrata → occupato); registro chiamate verificato su ognuno.
- [ ] **Step 2:** test di installazione explicit su debian-12 e alpine-3.22 → PASS.
- [ ] **Step 3:** demo aggiornata (`run-demo.sh seed`), screenshot finali guardati.
- [ ] **Step 4:** documenti (STATE: pezzo chiuso in attesa di merge; JOURNAL: decisioni e minori rinviati alla Fase 11; roadmap: Fase 2 pezzo 2; README: orari, rigenerazione notturna e orizzonte, failover, costo, limite).
- [ ] **Step 5: Commit** `test: prova end-to-end dell'instradamento` e `docs: Fase 2, pezzo 2 (instradamento)`.
