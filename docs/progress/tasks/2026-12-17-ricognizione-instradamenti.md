# Ricognizione dell'instradamento dinamico (Fase 5, pezzo 3, Task 1)

Data: 2026-12-17. Spec: `docs/superpowers/specs/2026-12-17-phase5-dynamic-routes-design.md`.
Piano: `docs/superpowers/plans/2026-12-17-phase5-dynamic-routes.md`, Task 1. Le ricerche strutturali
sono fatte con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`), i letterali
con grep. Righe verificate sul branch `feat/phase5-dynroutes` partito da `develop` (`d3daed7` più i due
commit di spec e piano).

## 1. Consumatori di `StasisEvent::Start`

| Dove | Forma | Nota |
|---|---|---|
| `ari/src/stasis.rs:150` | costruzione in `parse_stasis_event` | riceve `context` da `channel.dialplan.context` e `state` da `channel.state` |
| `server/src/sound_recorder.rs:385` | `Start { args, .. }` | già con `..`: nessun cambio |
| `server/src/call_services/mod.rs:688`, `:707` | `Start { ref args, .. }`, `Start { args, .. }` | già con `..` |
| `server/src/call_services/paging.rs:277` | `Start { channel, .. }` | già con `..` |
| `server/src/calls/mod.rs:422`, `:430`, `:438` | `Start { ref args, .. }`, `Start { args, .. }` | già con `..` |
| `server/src/calls/runner.rs:372` | `Start { channel, args }` | **unico pattern senza `..`**: diventa `Start { channel, args, .. }` |
| `server/src/flows/mod.rs:147` | `Start { args, .. }` | già con `..`; il Task 4 passa `context` e `state` alla sessione |
| Test che costruiscono l'evento | `ari/src/stasis.rs` (2), `ari/tests/it/stasis.rs:84`, server `tests/it/{call_services_paging,call_services_parking,call_services_conference (2),calls_app (2),calls_commands,call_services_filter (2),flows_app}.rs` | aggiornati con `context: None, state: None` (forma dell'evento; nessuna asserzione cambia) |

La sessione legge oggi `CONTEXT` (`flows/session.rs:76`) e `CHANNEL(state)` (`:162`) con
`get_variable`; `leave_from_channel` (`:433`) legge `CONTEXT` e resta così (§10.1).

## 2. Punti del §9 della spec

| Punto | Riga citata | Riga trovata | Esito |
|---|---|---|---|
| `DestinationKind` | `wire/src/destination.rs:21` | 21 | ok |
| `as_storage_str` | `:45` | 45 | ok |
| `validate_destination` | `route.rs:222` | 222 | ok: il ramo `_` usa già `validate_identifier`, quindi `dynamic_route` è validato senza un ramo nuovo |
| `ensure_destination_exists` | `route.rs:565` | 565 | `match` esaustivo: serve un ramo; `find_dynamic_route_by_name` è del Task 3 (vedi §6) |
| `Ref`, `is_call_step`, `target_of` | `references.rs:34`, `:84`, `:94` | 34, 84, 94 | ok |
| `collect_uses`, `call_steps` | `:144`, `:288` | 144, 288 | Task 3 (servono gli instradamenti caricati) |
| `destination_goto` | `config_gen_apps.rs:263` | 263 | ok |
| `exists` | `:484` | 484 | ok: falso per `dynamic_route` fino al Task 3 |
| `AppTargets::steps` (ramo generico) | `:577` | 577, ramo `_` a 626 | ok: il ramo generico scrive `destination_goto`; nessun ramo nuovo |
| `InboundTargets::steps` | `config_gen.rs:2041` | 2041, gruppo `Actuator` a 2074 | `DynamicRoute` aggiunto al gruppo |
| `ui_call_apps.rs` | `:123`, `:159`, `:200` | `kind_value` 123, `from_form` 159, `choices` 200 | `kind_value`/`from_form` nel Task 1; `choices` nel Task 6 |
| `ui_routes.rs` | `:185`, `:236`, `:485` | `kind_to_ui` 174-188, `destination_from_form` 220-240, `inbound_route_options` 485 | i primi due nel Task 1 |
| `services/mod.rs:369` | `destination_blockers` | 369 | generico: nessun cambio |
| `ui/src/server/routes.rs:275` | `DestinationType::ALL` | 275 | `DynamicRoute` con valore, etichetta e `href` |
| `ui/src/server/call_apps.rs:15` | `DestinationChoices.dynamic_routes` | 15 | **rimandato al Task 6** (vedi §6) |
| `ui/src/pages/destination.rs:26` | `options_of` | 26-41 | ramo `DynamicRoute` → `None` (nome scritto) fino al Task 6 |
| `ui/src/pages/inbound_routes.rs:85`, `:470` | `can_open`, scelte | 83-99, 470 | `match` esaustivo in `can_open`: ramo `DynamicRoute` → nessun collegamento fino al Task 6 |
| `tui/src/ui/destination.rs:83` | `options_of` | 75-91 | ramo `DynamicRoute` → `None` fino al Task 7 |

## 3. Dialplan degli attuatori

- `AppTargets::new` in `config_gen_apps.rs:438` riceve `actuators: BTreeMap<&str, &Actuator>`; il
  Task 3 aggiunge la mappa degli instradamenti accanto.
- `actuator_dialplan` in `config_gen_apps.rs:656`: `s` (`hop_guard` + `entry_steps`), `g…` in ordine
  di nome con `RESET_TIMEOUT` primo, `err` (audio d'errore), `T` e `i` verso `err`. È il modello di
  `dynamic_route_dialplan` (Task 3), con `err` che fa i passi verso il ripiego.
- Costanti in `config_gen_actuators.rs`: `FLOWS_APP`, `FLOW_HANDLED_VAR`, `ERR_EXTEN`, `ACTUATOR_ARG`,
  `ENTRY_TIMEOUT_S`, `entry_steps(slug, id)` (oggi con `ACTUATOR_ARG` fisso: il Task 3 lo
  parametrizza col tipo).

## 4. Giri, sessione, segreti, rotte in entrata

- **Chiamanti di `reject_cycle`** (cinque, come nella spec): `actuator.rs:290`, `ivr.rs:192`,
  `queue.rs:365`, `follow_me.rs:215`, `ring_group.rs:176`.
- **Sessione** (`server/src/flows/`): `admit` `session.rs:260` (rifiuta ogni `args[0]` diverso da
  `actuator`), `reject` `:290`, `leave_in_place` `:415`, `leave_from_channel` `:433`, `leave` `:457`;
  `reconcile` in `flows/reconcile.rs:51`, chiamato da `reconcile_until_done` (`flows/mod.rs:190`).
  `FLOW_KIND = "actuator"` sia in `session.rs:51` sia in `services/actuators.rs:49`.
- **`ActuatorSecretReferences`**: `tenant.rs:179` e `main.rs:578` (Task 5).
- **Rotte in entrata**: `InboundFormOptions` in `ui/src/server/routes.rs:401`, server function
  `inbound_route_options` in `ui/src/server/routes.rs:457` e backend in `server/src/ui_routes.rs:485`.

## 5. Conteggi da aggiornare nel Task 1

- `Module::ALL` 26 → 27; concedibili alle applicazioni 22 → 23 (`acl/src/{module,grants}.rs`).
- Seed ACL 16 → 17: `acl/tests/it/seed.rs` (righe con `vec![…, 16]` e la tabella `EXPECTED`),
  `server/tests/it/tenant_migrations_startup.rs:539` (`SEED_MIGRATIONS.steps.len()`).
- `TELEPHONY_MIGRATIONS` 21 → 22: `telephony/tests/it/actuators.rs:102` (`vec![21]` dopo il
  rollback a 20) e `telephony/tests/it/directory_store.rs:81`, `:200` (`vec![20, 21]`).
- Elenco dei tipi di destinazione del pannello: `ui/tests/it/call_apps_text.rs` (uscite delle code: 10
  → 11).
- `FlowRun` con il campo nuovo `fallback`: letterali nei test di heimdall (`runs.rs`, `tests/runs.rs`)
  e del server (`ui_actuators`, `tui_contract`, `tui_channel`, `actuators_service`,
  `api_v1_actuators`) e nella sessione (`flows/session.rs:183`, `:300`, sempre `false` per gli
  attuatori); `FlowRunSummary` nei servizi (`services/actuators.rs:727`) e nel test della TUI
  (`render_actuators.rs:876`).

## 6. Scostamenti dalla spec e dal brief

- **`ensure_destination_exists`**: il ramo `DynamicRoute` legge direttamente la collezione
  `dynamic_routes` per nome (`count_documents`), in attesa di `find_dynamic_route_by_name` del Task 3,
  che lo sostituisce. Senza un ramo il `match` non compila.
- **`DestinationChoices.dynamic_routes`** (`ui/src/server/call_apps.rs`): non aggiunto nel Task 1. Il
  campo nuovo obbliga a toccare ogni letterale di `DestinationChoices` (pagine di registrazioni,
  rotte in entrata, TUI e test), cioè proprio gli elenchi che il brief rimanda ai Task 6 e 7. Fino ad
  allora il selettore fa scrivere il nome (come senza `DynamicRoutes: Elenco`).
- **`ui/src/pages/inbound_routes.rs`** (`can_open`): non è fra i file del Task 1, ma il `match` è
  esaustivo; il ramo `DynamicRoute` non apre la pagina (nessun permesso nel pannello prima del
  Task 6).
- **`follow_me.rs`**: nessun cambio al codice. Il controllo dei tipi ammessi è già un elenco
  positivo (interno, esterno, ring group, coda) e rifiuta ogni altro tipo, compreso
  `dynamic_route`: il Ruling 9 è coperto dal test `follow_me_rejects_dynamic_route`.
- **`FlowRunDetail.destination`**: esiste già (esito `goto`); il Task 1 aggiunge solo
  `#[serde(default)]` e il commento che vale anche per il ripiego.
