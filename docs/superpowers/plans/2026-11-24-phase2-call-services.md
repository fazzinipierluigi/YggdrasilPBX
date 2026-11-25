# Servizi di chiamata: parcheggio, paging e filtro segretaria (Fase 2, pezzo 4) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** parcheggio, paging e filtro segretaria per tenant, controllati in Rust via ARI, con REST, web, TUI e prova SIPp su Asterisk reale.

**Architecture:** il dialplan generato consegna la chiamata all'applicazione Stasis `yggdrasil-services`, con un ramo di riserva se l'applicazione non è connessa. Le decisioni sono funzioni pure in `yggdrasil-telephony`; il runtime in `yggdrasil-server/src/call_services/` controlla canali e bridge. I parcheggi attivi stanno in MongoDB e vengono riconciliati a ogni connessione ARI.

**Tech Stack:** Rust, Axum, Leptos/rust-ui, ratatui, MongoDB, Asterisk 22.11 (ARI, Stasis, AstDB), SIPp.

**Spec:** `docs/superpowers/specs/2026-11-24-phase2-call-services-design.md`

## Global Constraints

- Branch `feat/phase2-call-services`; commit senza alcuna attribuzione AI (niente `Co-Authored-By`, niente `Claude-Session`). Nessun push. A fine branch merge fast-forward locale in `develop`.
- Testi, commenti, commit e documenti in italiano con accenti corretti.
- Ricerche strutturali con `codebase-memory-mcp`; grep solo per letterali e configurazione.
- Nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione. Ogni task chiude con `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings` puliti.
- Asterisk resta figlio di `yggdrasil`: supervisione, unit systemd e OpenRC non cambiano.
- Il tenant di una sessione viene solo dagli argomenti di `Stasis()` scritti dal dialplan generato. Nessun log riporta numeri di telefono.
- Parcheggio, paging e `*48` non sono raggiungibili da trunk, IVR o rotte in entrata.
- Valori: slot 1-100; timeout lotto predefinito 120 s, intervallo 10-3600; ritorno a chi ha parcheggiato 30 s; `TIMEOUT(absolute)` parcheggio = timeout lotto + 300 s; membri paging 1-100; durata paging predefinita 120 s; `TIMEOUT(absolute)` paging = durata + 30 s; squillo segretaria predefinito 20 s; codici `*47` e `*48`.
- UI solo con componenti rust-ui, `ListGrid`, `EditPageHeader`, `Toast`, tutta larghezza; screenshot chiaro/scuro a 1440 e 390 guardati.
- Spuntare ogni casella appena il passo è fatto, sul piano nel checkout principale.

## Review Focus

1. Timeout e ripresa dello stesso slot nello stesso istante: esattamente uno vince, nessuna chiamata resta senza uscita (test nel Task 7).
2. Chi ha ripreso riaggancia, oppure riaggancia il parcheggiato durante il collegamento: l'altro viene chiuso, lo slot si libera e il BLF torna libero (test nel Task 7).
3. Interno che ha parcheggiato cancellato prima del timeout: la chiamata va alla destinazione di riserva del lotto (test nel Task 7).
4. Filtro con tutte le segretarie cancellate o non registrate: la chiamata prende l'uscita «nessuna risposta», mai silenzio (test nei Task 6 e 9).
5. Una rigenerazione della configurazione con chiamate parcheggiate o un paging attivo non le interrompe (test nel Task 14).

---

### Task 1: Prova su Asterisk reale (cancello del piano)

**Files:**
- Create: `packaging/test/sipp/spike-services/` (scenari SIPp e `run.sh`), `docs/progress/tasks/2026-11-24-prova-ari-servizi.md`
- Modify: spec, sezione nuova «Scostamenti decisi in esecuzione» solo se la prova cambia il design

**Interfaces:**
- Produces: la sequenza ARI verificata per i tre comportamenti, citata dai Task 2 e 7.

- [x] **Step 1: Avviare Asterisk 22.11 del tarball in un container con un dialplan minimo e un'app Stasis di prova guidata da `curl` e `websocat` o da un piccolo binario di prova**
- [x] **Step 2: Provare il trasferimento assistito.** A parla con B, A consulta il numero del lotto (canale in Stasis), A invia REFER con `Replaces`. Registrare eventi ricevuti (`ChannelTransfer`, `BridgeAttendedTransfer`, `StasisStart` con `replace_channel`) e quale canale resta nell'app.
- [x] **Step 3: Provare `TIMEOUT(absolute)`.** Impostato dal dialplan prima di `Stasis()`: verificare che chiuda il canale con WebSocket disconnesso, e che `POST /channels/{id}/variable` con `TIMEOUT(absolute)=0` lo annulli.
- [x] **Step 4: Provare i trasferimenti da un bridge Stasis.** Conversazione ripresa in un bridge `mixing`: REFER cieco e assistito di una delle due parti. Registrare esito ed eventi.
- [x] **Step 5: Provare che i canali restino vivi chiudendo il solo WebSocket e riaprendolo**, e che `GET /channels` e `GET /bridges` li restituiscano.
- [x] **Step 6: Scrivere gli esiti in `docs/progress/tasks/2026-11-24-prova-ari-servizi.md`.** Se uno dei tre comportamenti non è realizzabile, **fermarsi e tornare dall'utente** senza iniziare il Task 2.
- [x] **Step 7: Commit** `test: prova ARI di trasferimenti e limite assoluto`

### Task 2: Client ARI — bridge, controllo dei canali, eventi

**Files:**
- Create: `crates/yggdrasil-ari/src/bridges.rs`
- Modify: `crates/yggdrasil-ari/src/client.rs`, `stasis.rs`, `lib.rs`
- Test: `crates/yggdrasil-ari/tests/` (fake ARI esistente, stesso stile dei test del client)

**Interfaces:**
- Produces, su `AriClient`:
  - `create_bridge(&self, id: &str, kind: &str) -> Result<(), AriError>`; `destroy_bridge(&self, id: &str)`; `add_to_bridge(&self, bridge: &str, channel: &str, role: Option<&str>, mute: bool)`; `remove_from_bridge(&self, bridge: &str, channel: &str)`; `bridges(&self) -> Result<Vec<AriBridge>, AriError>`
  - `start_moh(&self, channel: &str, class: Option<&str>)`; `stop_moh(&self, channel: &str)`; `ring(&self, channel: &str)`; `stop_ring(&self, channel: &str)`
  - `continue_in_dialplan(&self, channel: &str, context: &str, extension: &str, priority: u32)`
  - `get_variable(&self, channel: &str, name: &str) -> Result<Option<String>, AriError>`; `set_variable(&self, channel: &str, name: &str, value: &str)`
  - `originate_to_app(&self, request: &AppOriginate) -> Result<String, AriError>` (restituisce l'id del canale)
  - `set_device_state(&self, device: &str, state: &str)`
- `pub struct AppOriginate { pub endpoint: String, pub app: String, pub app_args: Vec<String>, pub originator: Option<String>, pub caller_id: Option<String>, pub timeout_s: u32, pub variables: BTreeMap<String, String> }`; gli header SIP passano in `variables` come `PJSIP_HEADER(add,Nome)`.
- `pub struct AriBridge { pub id: String, pub channels: Vec<String> }`
- `StasisEvent` guadagna: `Answered { channel }` (da `ChannelStateChange` a `Up`), `Destroyed { channel, cause: i32 }` (da `ChannelDestroyed`), `Transfer { channel, replaced: Option<String> }` secondo gli eventi trovati nel Task 1, `Connected` (evento di riconnessione del WebSocket, con `channel` vuoto).
- `run_stasis_app` resta compatibile con `sound_recorder`: gli eventi nuovi non devono alterarne le sessioni.

- [x] **Step 1: Scrivere i test falliti** `bridge_calls_hit_the_expected_paths`, `originate_to_app_sends_app_args_and_variables`, `parse_stasis_event_reads_answered_destroyed_and_transfer`, `reconnection_emits_connected`, `recorder_ignores_new_events`
- [x] **Step 2: Eseguire `cargo test -p yggdrasil-ari`: FAIL per simboli mancanti**
- [x] **Step 3: Implementare in `bridges.rs` e `client.rs`, riusando `expect_success`; id di canale e bridge codificati nel percorso**
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-ari`: PASS**
- [x] **Step 5: Commit** `feat: ARI con bridge, controllo dei canali ed eventi di trasferimento`

### Task 3: Dominio — parcheggio

**Files:**
- Create: `crates/yggdrasil-telephony/src/parking.rs`
- Modify: `lib.rs`, `migrations.rs` (versione 9), `references.rs` (`number_taken` copre lotti e slot; `Ref` nuove varianti)
- Test: `crates/yggdrasil-telephony/tests/parking.rs`

**Interfaces:**
- Produces:
  - `pub struct ParkingLot { name, number, first_slot: u32, slot_count: u8, timeout_s: u32, on_timeout: ParkTimeout, fallback: Destination, music_class: Option<String>, announce_slot: bool }`
  - `pub enum ParkTimeout { ReturnToParker, Destination(Destination) }`
  - `pub enum ParkState { Reserved, Parked, Connected }`
  - `pub struct ParkedCall { lot, slot: u32, channel, state: ParkState, parked_by: Option<String>, caller: String, parked_at: DateTime, deadline: DateTime, bridge: Option<String> }`
  - CRUD: `create_lot`, `find_lot`, `list_lots`, `update_lot`, `delete_lot` (stessa forma di `ring_group.rs`)
  - Store atomico: `claim_slot(db, &ParkedCall) -> Result<bool, TelephonyError>` (indice unico lotto+slot), `take_parked(db, lot, slot, new_state: ParkState, bridge: Option<&str>) -> Result<Option<ParkedCall>, _>` (transizione atomica solo da `Parked`), `expire_parked(db, lot, slot, now) -> Result<Option<ParkedCall>, _>`, `release_slot(db, lot, slot, channel) -> Result<bool, _>`, `list_parked(db, lot: Option<&str>)`
  - Puro: `pick_slot(lot: &ParkingLot, requested: Option<u32>, occupied: &BTreeSet<u32>) -> Option<u32>`, `occupied_in_removed_range(old: &ParkingLot, new: &ParkingLot, occupied: &BTreeSet<u32>) -> Vec<u32>`

- [x] **Step 1: Scrivere i test falliti** `pick_slot_takes_lowest_free`, `pick_slot_with_busy_request_falls_to_first_free`, `full_lot_has_no_slot`, `lot_validation_enforces_ranges` (slot 1-100, timeout 10-3600), `lot_and_slots_share_the_number_space`, `claim_slot_is_exclusive`, `take_parked_wins_once_under_concurrency`, `expire_and_take_cannot_both_win`, `shrinking_a_lot_reports_occupied_slots`
- [x] **Step 2: Eseguire `cargo test -p yggdrasil-telephony --test parking`: FAIL**
- [x] **Step 3: Implementare; migrazione 9 con collezioni `parking_lots` e `parked_calls`, indici unici su `name`, `number` e su `(lot, slot)`, con `down` che li rimuove**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: lotti di parcheggio e stato degli slot`

### Task 4: Dominio — paging, filtro e permessi

**Files:**
- Create: `crates/yggdrasil-telephony/src/page_group.rs`, `secretary_filter.rs`
- Modify: `lib.rs`, `migrations.rs` (versione 10), `references.rs`, `crates/yggdrasil-acl/src/module.rs`, `seed.rs`
- Test: `crates/yggdrasil-telephony/tests/page_group.rs`, `tests/secretary_filter.rs`

**Interfaces:**
- Produces:
  - `pub struct PageGroup { name, number, members: Vec<String>, mode: PageMode, skip_busy: bool, auto_answer: AutoAnswer, max_seconds: u32, allowed_classes: Vec<String> }`
  - `pub enum PageMode { OneWay, TwoWay }`; `pub enum AutoAnswer { Auto, CallInfo, AlertInfo, Intercom, None }`; `AutoAnswer::headers(&self) -> Vec<(&'static str, &'static str)>` con `Call-Info: answer-after=0`, `Alert-Info: auto answer`, `Alert-Info: intercom`
  - `pub struct SecretaryFilter { extension, active_copy: bool, secretaries: Vec<String>, strategy: FilterStrategy, ring_seconds: u8, pass_numbers: Vec<String>, pass_extensions: Vec<String>, no_answer: FilterExit }`
  - `pub enum FilterStrategy { RingAll, Ordered }`; `pub enum FilterExit { RingTarget, Destination(Destination), Hangup }`
  - Puro: `filter_decision(filter: &SecretaryFilter, caller: &str, caller_is_internal: bool) -> FilterDecision` con `enum FilterDecision { Pass, Screen }`; `can_bypass(filter: &SecretaryFilter, transferor: &str) -> bool`
  - CRUD dei due tipi, come `ring_group.rs`; `Module::Parking`, `Module::Paging`, ruoli predefiniti come per `RingGroups`.

- [x] **Step 1: Scrivere i test falliti** `auto_answer_headers_match_each_method`, `page_group_validation`, `page_group_uses_the_number_space`, `secretary_and_target_always_pass`, `listed_numbers_and_patterns_pass`, `other_callers_are_screened`, `only_a_secretary_can_bypass`, `filter_rejects_self_as_secretary`, `acl_seed_includes_parking_and_paging`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare; migrazione 10 con `page_groups` e `secretary_filters` e relativi indici unici. I pattern riusano `validate_pattern` e `pattern_matches`**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: gruppi di paging, filtro segretaria e permessi`

### Task 5: Generazione — parcheggio e paging

**Files:**
- Create: `crates/yggdrasil-telephony/src/config_gen_services.rs`
- Modify: `config_gen.rs` (lettura delle entità nuove, `SERVICE_CODES`, `is_internal_number`), `config_gen_apps.rs` solo per i punti di aggancio
- Test: `crates/yggdrasil-telephony/tests/call_services_dialplan.rs` (interprete `tests/dialplan/mod.rs`)

**Interfaces:**
- Produces: `pub const SERVICES_APP: &str = "yggdrasil-services"`; argomenti `Stasis(yggdrasil-services,park,<slug>,<lotto>,<slot o vuoto>)`, `retrieve,<slug>,<lotto>,<slot>`, `page,<slug>,<gruppo>`, `filter,<slug>,<interno>`; variabile `YGG_SERVICE_FALLBACK` con il context di riserva; `hint` `Custom:ygg-{slug}-park-{slot}` per ogni slot.

- [x] **Step 1: Scrivere i test falliti** `lot_and_slot_enter_stasis_with_generated_args`, `park_fallback_goes_to_lot_reserve`, `retrieve_and_page_fallback_is_busy`, `park_sets_absolute_timeout`, `page_sets_absolute_timeout`, `each_slot_has_a_hint`, `page_refused_to_unauthorized_class`, `trunk_cannot_reach_slots_or_groups`, `two_tenants_never_share_contexts`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare nel file nuovo, con nomi di context passati da `context_name`**
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-telephony`: PASS**
- [x] **Step 5: Commit** `feat: dialplan di parcheggio e paging`

### Task 6: Generazione — filtro, `*47` e `*48`

**Files:**
- Modify: `config_gen_services.rs`, `config_gen.rs` (`plan_extension`, `SERVICE_CODES` con `*47`; pattern `_*48X!` trattato come `SOUND_RECORD_PATTERN` in `is_internal_number`)
- Test: `crates/yggdrasil-telephony/tests/call_services_dialplan.rs`

**Interfaces:**
- Produces: chiave AstDB `ygg/{slug}/secretary/{interno}`; context `tenant-{slug}-sf_{interno}` con le destinazioni `screen`, `pass`, `exit`, raggiungibili con `continue` dal runtime del Task 9.

- [x] **Step 1: Scrivere i test falliti** `direct_call_to_active_filter_enters_stasis`, `inactive_filter_rings_normally`, `queue_and_ring_group_legs_skip_the_filter`, `fallback_keeps_all_exceptions`, `fallback_screens_others_then_no_answer`, `fallback_with_no_valid_secretary_takes_the_exit`, `star47_toggles_only_own_filter`, `star48_passes_only_for_a_secretary`, `star48_is_unreachable_from_trunk`, `external_number_shaped_like_star48_is_refused`, `pass_flows_into_follow_me`, `filtered_secretary_is_not_filtered_twice`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare; le eccezioni del ramo di riserva sono generate dagli stessi dati di `filter_decision`**
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-telephony`: PASS**
- [x] **Step 5: Commit** `feat: dialplan del filtro segretaria e codici *47 e *48`
- [x] Test generale di univocità: per due tenant `acme` e `acme-filter` con tutte le entità, ogni context generato ha un suffisso senza `-` dopo lo slug e nessun nome è condiviso (chiesto dall'utente il 2026-11-24)

### Task 7: Runtime — dispatcher, parcheggio e riconciliazione

**Files:**
- Create: `crates/yggdrasil-server/src/call_services/mod.rs`, `parking.rs`, `reconcile.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs`, `main.rs` (avvio accanto a `run_recorder`)
- Test: `crates/yggdrasil-server/tests/call_services_parking.rs` (fake ARI + Mongo reale)

**Interfaces:**
- Consumes: Task 2, Task 3, sequenze del Task 1.
- Produces: `pub async fn run_call_services(ari: AriClient, ws_url: String, context: ServicesContext, shutdown: impl Future<Output = ()> + Send + 'static)`; `ServicesContext { mongo, ... }`; `dispatch` che apre una sessione per canale in base a `args[0]` e rifiuta argomenti non validi rimandando al ramo di riserva; `reconcile(context, ari) -> Result<ReconcileReport, ServiceError>`.

- [x] **Step 1: Scrivere i test falliti** `blind_park_takes_a_slot_and_plays_moh`, `requested_busy_slot_uses_first_free`, `full_lot_goes_to_reserve`, `direct_call_reserves_announces_and_releases`, `retrieve_bridges_the_two_channels`, `empty_slot_refuses`, `double_retrieve_connects_only_one`, `timeout_returns_to_parker`, `parker_no_answer_goes_to_reserve`, `deleted_parker_goes_to_reserve`, `timeout_and_retrieve_race_has_one_winner`, `hangup_of_either_side_closes_and_frees_slot`, `blf_follows_slot_state`, `reconnect_resumes_deadline`, `reconnect_expired_goes_to_timeout_exit`, `reconnect_leaves_connected_call_intact`, `startup_clears_records_without_channel`, `unknown_channel_goes_to_its_fallback`, `tenant_comes_only_from_args`
- [x] **Step 2: Eseguire `cargo test -p yggdrasil-server --test call_services_parking`: FAIL**
- [x] **Step 3: Implementare; il timer di ogni parcheggio è un task che chiama `expire_parked`, la cui riuscita è l'unica autorizzazione a spostare la chiamata**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: runtime del parcheggio e riconciliazione`

### Task 8: Runtime — paging

**Files:**
- Create: `crates/yggdrasil-server/src/call_services/paging.rs`
- Modify: `call_services/mod.rs`, `reconcile.rs`
- Test: `crates/yggdrasil-server/tests/call_services_paging.rs`

**Interfaces:**
- Consumes: `AppOriginate`, `PageGroup`, `AutoAnswer::headers`.
- Produces: `pub(crate) async fn page_session(context: &ServicesContext, ari: &AriClient, channel: &str, slug: &str, group: &str, events: UnboundedReceiver<StasisEvent>)`.

- [x] **Step 1: Scrivere i test falliti** `originates_every_registered_phone_except_caller`, `one_way_members_are_muted`, `two_way_members_can_talk`, `headers_follow_the_group_method`, `busy_member_is_skipped`, `skip_busy_off_still_calls_member`, `no_reachable_member_is_busy_tone`, `caller_hangup_ends_page`, `max_duration_ends_page`, `member_hangup_keeps_page`, `reconnect_closes_active_page`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare con un bridge `mixing` per sessione, distrutto in ogni uscita**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: runtime del paging`

### Task 9: Runtime — filtro e stato in AstDB

**Files:**
- Create: `crates/yggdrasil-server/src/call_services/filter.rs`, `crates/yggdrasil-server/src/services/secretary.rs`
- Modify: `call_services/mod.rs`, `services/mod.rs`, `services/queue_agents.rs` (`sync_tenant` semina e rilegge lo stato del filtro come il follow-me)
- Test: `crates/yggdrasil-server/tests/call_services_filter.rs`

**Interfaces:**
- Consumes: `filter_decision`, context del Task 6.
- Produces: `pub async fn get`, `set`, `toggle`, `sync_tenant` in `services::secretary`, stessa forma di `services::follow_me`.

- [x] **Step 1: Scrivere i test falliti** `allowed_caller_continues_to_pass`, `screened_caller_continues_to_screen`, `missing_filter_continues_to_pass`, `no_valid_secretary_takes_exit`, `state_key_seeded_only_if_missing`, `orphan_state_key_removed`, `phone_toggle_copied_to_mongo`, `set_with_asterisk_down_changes_nothing`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare: la sessione decide e chiama subito `continue_in_dialplan`, senza restare in Stasis**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: runtime del filtro segretaria e stato attivo`

### Task 10: Servizi e REST

**Files:**
- Create: `crates/yggdrasil-server/src/services/parking.rs`, `services/paging.rs`, `src/parking.rs`, `src/paging.rs`
- Modify: `services/mod.rs`, `lib.rs`, `main.rs`, `extensions.rs` (rotte del filtro)
- Test: `crates/yggdrasil-server/tests/call_services_api.rs`

**Interfaces:**
- Produces: `services::parking::{list, get, create, update, delete, live}`, `services::paging::{list, get, create, update, delete}`, stessa forma di `services::ring_groups`. REST `/api/parking-lots`, `/api/parking-lots/{name}/live`, `/api/page-groups`, `/api/extensions/{number}/secretary-filter`, con il prefisso tenant usato dalle rotte esistenti.

- [x] **Step 1: Scrivere i test falliti** `crud_requires_module_permissions`, `write_regenerates_and_reloads`, `number_collision_is_409`, `shrink_or_delete_with_calls_is_refused_with_slots`, `live_shows_slot_caller_and_remaining`, `live_masks_numbers_without_personal_data`, `filter_requires_extensions_permission`, `tenants_are_isolated`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare riusando `regenerate_and_reload` e il mascheramento dei numeri del registro**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: servizi e REST di parcheggio, paging e filtro`

### Task 11: Registro chiamate

**Files:**
- Modify: `crates/yggdrasil-server/src/cdr/collector.rs`, `crates/yggdrasil-telephony/src/cdr/` (passaggi nuovi), etichette in `yggdrasil_ui`
- Test: `crates/yggdrasil-server/tests/` accanto ai test esistenti del collettore

**Interfaces:**
- Produces: passaggi `parked`, `retrieved`, `park_timeout`, `paging`, `screened`, `passed_by_secretary`, mostrati come «parcheggiata», «ripresa», «timeout parcheggio», «paging», «filtrata», «passata dalla segretaria».

- [x] **Step 1: Scrivere i test falliti** `park_and_retrieve_stay_in_one_record`, `timeout_return_is_recorded`, `page_members_are_grouped_under_the_call`, `filter_steps_are_recorded`, `service_channels_are_not_legs`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: parcheggio, paging e filtro nel registro chiamate`

### Task 12: Pannello web

**Files:**
- Create: `crates/yggdrasil-ui/src/pages/parking.rs`, `pages/paging.rs`, `pages/secretary_filter.rs`, `crates/yggdrasil-ui/src/server/call_services.rs`, `crates/yggdrasil-server/src/ui_call_services.rs`
- Modify: `crates/yggdrasil-ui/src/app.rs`, `layout.rs`, `pages/mod.rs`, `pages/extensions.rs`, `call_apps.rs` (testi e validazioni condivisi), `crates/yggdrasil-server/src/ui_auth.rs`
- Test: `crates/yggdrasil-server/tests/ui_call_services.rs`, `crates/yggdrasil-ui/tests/manage_pages.rs`

**Interfaces:**
- Consumes: servizi del Task 10.
- Produces: pagine Parcheggio (lotti e slot dal vivo) e Paging nel gruppo Telefonia; filtro nella pagina dell'interno, accanto al follow-me; il dettaglio del lotto mostra il numero da assegnare ai tasti BLF.

- [x] **Step 1: Scrivere i test falliti** `pages_render_for_allowed_roles`, `pages_forbidden_without_module`, `lot_form_validates_ranges`, `live_slots_render`, `filter_section_saves_and_toggles`, `no_raw_controls_in_new_pages`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare con i soli componenti del registro rust-ui**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Aggiornare il seed della demo (`packaging/dev/run-demo.sh`), avviarla e guardare ogni pagina nuova in chiaro e scuro, a 1440 e 390**
- [x] **Step 6: Commit** `feat: pagine di parcheggio, paging e filtro`

### Task 13: TUI

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/parking.rs`, `ui/paging.rs`, `ui/secretary_filter.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `ui/mod.rs`, `ui/shell.rs`, `ui/manage.rs`, `ui/app.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`
- Test: `crates/yggdrasil-tui/tests/render_manage.rs`, test di dispatch esistenti

**Interfaces:**
- Consumes: servizi del Task 10, testi condivisi del Task 12.

- [x] **Step 1: Scrivere i test falliti** `parking_list_and_live_render`, `paging_form_edits_members`, `filter_form_saves`, `dispatch_enforces_permissions`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare come `ui/ring_groups.rs`**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: parcheggio, paging e filtro nella TUI`

### Task 14: Prova end-to-end e documenti

**Files:**
- Create: scenari in `packaging/test/sipp/`
- Modify: `packaging/test/in-container-test.sh` (sezione `16j`), `packaging/README.md`, `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`

- [x] **Step 1: Scrivere la sezione 16j con tutti i casi del §8 della spec, più: una rigenerazione della configurazione con una chiamata parcheggiata e un paging attivo non li interrompe**
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`. Atteso: exit 0**
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`. Atteso: exit 0, sezione 16j verde**
- [x] **Step 4: Eseguire lo stesso test su `alpine-3.22`. Atteso: exit 0, sezione 16j verde**
- [x] **Step 5: Eseguire `cargo test --workspace`, clippy e fmt. Atteso: 0 falliti**
- [x] **Step 6: Aggiornare README, roadmap, JOURNAL e STATE con esiti e limiti reali, compreso il fatto che la risposta automatica è provata sugli header e non su telefoni fisici**
- [x] **Step 7: Commit** `test: prova end-to-end dei servizi di chiamata`
