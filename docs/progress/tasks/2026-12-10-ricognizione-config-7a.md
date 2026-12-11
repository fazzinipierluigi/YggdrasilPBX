# Ricognizione della configurazione del tenant, parte a (Fase 4, pezzo 7a, Task 1)

Data: 2026-12-11. Spec: `docs/superpowers/specs/2026-12-10-phase4-tenant-config-a-design.md`
(§15, §19, §22-§24). Piano: `docs/superpowers/plans/2026-12-10-phase4-tenant-config-a.md`,
Task 1. Ruling vincolanti: preflight P1-P17 del ledger
`.superpowers/sdd/2026-12-10-phase4-tenant-config-a/progress.md`.

Metodo: struttura con codebase-memory (tipi di dominio, servizi); letterali, test e script con
grep e con tre script usa-e-getta (non committati) che contano per funzione di test e per
sezione. Base: `af347bf`. I numeri di riga sono quelli di `af347bf`.

## Esito in breve

| Voce | Esito |
|---|---|
| Test Rust (Step 1) | i 14 file del §22 confermati; **1.377** righe con `assert` in tutto, come linea di base per file (tabella sotto); 8 test elencano `PermissionDeclaration` vecchie; 6 file montano router di 7a insieme a router di 7b o d'altro |
| End-to-end (Step 2) | i 26 conteggi del §23.1 e i 2 del preambolo tornano tutti (righe che nominano un percorso di 7a, compreso il testo dei `check`); linee di base dei `check` per sezione sotto |
| Demo (Step 2) | **31** chiamate di 7a, non 18: scostamento dalla spec (Ruling P13) |
| Valori f4g (Step 3) | 173, 174, 175, 5122-5124 e `f4g*` liberi; DID scelto **`0612000173`** (libero) |
| Fallback (Step 4) | 404 HTML del pannello per ogni metodo: l'atteso di `old_config_routes_gone` |
| Mappatura della v1 | un solo test esistente la fissava: `api_v1_core::service_error_mapping` (400 per `Malformed`, `internal` per `Unavailable`), aggiornato; la ricognizione del piano diceva «atteso nessuno» |
| Contratti per i Task 2-6 | elencati in fondo |

## Step 1: test Rust

### Linea di base delle asserzioni

`grep -c 'assert' crates/yggdrasil-server/tests/it/<file>.rs` a `af347bf`. Dopo la conversione
(Task 7) il conteggio di ogni file, più quello delle asserzioni spostate nei file `api_v1_*` nuovi,
non può scendere (Review Focus 2).

| File | `assert` | Test che toccano 7a / test del file (`#[test]` e `#[tokio::test]`) | Elenca `PermissionDeclaration` vecchie | Router montati insieme |
|---|---|---|---|---|
| `extensions.rs` | 80 | 17 / 19 (più gli aiuti `extension_fixture`, `put_options`, `get_extension`) | no | solo `extensions::router` |
| `hotdesk.rs` | 168 | 15 / 27 | sì, `every_new_extension_endpoint_declares_its_permission` | `extensions` + `classes` |
| `trunks.rs` | 51 | 13 / 13 (più l'aiuto `trunk_json`) | no | solo `trunks::router` |
| `call_routes.rs` | 132 | 11 / 11 | sì, `every_route_endpoint_declares_its_permission` | `call_routes` + `trunks` + `extensions` |
| `routing_rules.rs` | 88 | 9 / 9 | sì, `every_rules_endpoint_declares_its_permission` | `call_routes` + `trunks` |
| `classes.rs` | 30 | 5 / 5 | sì, `every_class_endpoint_declares_its_permission` | `classes` + `call_routes` + `extensions` |
| `schedules.rs` | 79 | 9 / 9 | sì, `every_schedule_endpoint_declares_its_permission` | `schedules` + `settings` + `call_routes` |
| `telephony_end_to_end.rs` | 15 | 2 / 2 | no | `extensions` + `trunks` + **`queues` (7b)** + `health_router` |
| `voicemail_spool.rs` | 42 | 1 / 7 | no | solo `extensions::router` |
| `api_v1_personal.rs` | 194 | 4 / 26 | no | `extensions::router` in un campo della fixture, accanto alla v1 |
| `call_apps_api.rs` | 142 | 6 / 37 | sì, `every_new_route_declares_its_permission` (anche rotte di 7b) | `extensions` + `trunks` + `call_routes` + `settings` + **`sounds`, `ivrs`, `ring_groups`, `queues` (7b)** |
| `call_services_api.rs` | 127 | 4 / 11 | sì, `every_new_route_declares_its_permission` (anche rotte di 7b) | `extensions` + **`parking`, `paging` (7b)** |
| `recordings_api.rs` | 100 | 1 / 8 | no | `call_routes` + `extensions` + **`recordings::rest`, `queues`, `conferences` (7b)** |
| `voicemail_api.rs` | 129 | 2 / 7 | sì, `every_new_route_declares_its_permission` (anche rotte di 7b) | `settings` + **`voicemail::rest` (7b)** |
| **Totale** | **1.377** | | 8 test | 6 file con router di 7b |

Nei quattro `every_new_route_declares_its_permission` / `every_*_declares_its_permission` misti
(`call_apps_api.rs`, `call_services_api.rs`, `voicemail_api.rs`, `hotdesk.rs`) le voci di 7b
restano, quelle di 7a passano ai percorsi v1.

### Test per test

Percorsi normalizzati (`{number}`, `{name}`) dai letterali e dalle stringhe di `format!`; la
colonna «Chiamate» conta le occorrenze nel corpo della funzione. Gli aiuti che chiamano rotte
sono marcati «aiuto». Esclusi `/extensions/{n}/voicemail` e `/settings/recordings` (7b). Gli
otto test che elencano solo `PermissionDeclaration` (stringhe `"PUT /{tenant}/…"`) sono nella
tabella precedente, non qui.

| File | Test (o aiuto) | Chiamate | Rotte di oggi | Rotte v1 |
|---|---|---|---|---|
| `extensions.rs` | `list_with_elenco_permission_returns_200` | 1 | `extensions` | /api/v1/extensions |
| `extensions.rs` | `list_without_sufficient_permission_returns_403` | 1 | `extensions` | /api/v1/extensions |
| `extensions.rs` | `create_with_scrittura_permission_returns_201_and_triggers_config_regen` | 1 | `extensions` | /api/v1/extensions |
| `extensions.rs` | `create_with_duplicate_number_returns_409` | 2 | `extensions` | /api/v1/extensions |
| `extensions.rs` | `get_unknown_number_returns_404` | 1 | `extensions/{number}` | /api/v1/extensions/{number} |
| `extensions.rs` | `delete_with_scrittura_permission_removes_extension` | 2 | `extensions`, `extensions/{number}` | /api/v1/extensions; /api/v1/extensions/{number} |
| `extensions.rs` | `create_with_invalid_number_returns_400_and_does_not_touch_config` | 1 | `extensions` | /api/v1/extensions |
| `extensions.rs` | `create_response_exposes_sip_password_but_get_does_not` | 2 | `extensions`, `extensions/{number}` | /api/v1/extensions; /api/v1/extensions/{number} |
| `extensions.rs` | `put_valid_extension_updates_and_regenerates_config` | 3 | `extensions`, `extensions/{number}` | /api/v1/extensions; /api/v1/extensions/{number} |
| `extensions.rs` | `put_unknown_extension_returns_404_and_does_not_regenerate_config` | 2 | `extensions`, `extensions/{number}` | /api/v1/extensions; /api/v1/extensions/{number} |
| `extensions.rs` | `delete_unknown_extension_returns_404_and_does_not_regenerate_config` | 2 | `extensions`, `extensions/{number}` | /api/v1/extensions; /api/v1/extensions/{number} |
| `extensions.rs` | `create_with_number_of_existing_queue_returns_409_without_config_regen` | 1 | `extensions` | /api/v1/extensions |
| `extensions.rs` | `create_with_reserved_number_new_returns_400_and_does_not_touch_config` | 1 | `extensions` | /api/v1/extensions |
| `extensions.rs` | aiuto `extension_fixture` | 1 | `extensions` | /api/v1/extensions |
| `extensions.rs` | aiuto `put_options` | 1 | `extensions/{number}/options` | PATCH /api/v1/extensions/{number} |
| `extensions.rs` | aiuto `get_extension` | 1 | `extensions/{number}` | /api/v1/extensions/{number} |
| `extensions.rs` | `encryption_round_trip_and_422_without_tls` | 7 | `extensions`, `extensions/{number}` | /api/v1/extensions; /api/v1/extensions/{number} |
| `extensions.rs` | `put_without_encryption_keeps_it` | 4 | `extensions/{number}` | /api/v1/extensions/{number} |
| `extensions.rs` | `encryption_refused_for_phone_without_secure_sip` | 1 | `extensions/{number}` | /api/v1/extensions/{number} |
| `extensions.rs` | `invalid_caller_id_leaves_encryption_unchanged` | 1 | `extensions/{number}` | /api/v1/extensions/{number} |
| `hotdesk.rs` | `options_and_pin_are_set_and_never_returned` | 10 | `extensions`, `extensions/{number}`, `extensions/{number}/options`, `extensions/{number}/pin` | /api/v1/extensions; /api/v1/extensions/{number}; PATCH /api/v1/extensions/{number}; /api/v1/extensions/{number}/pin |
| `hotdesk.rs` | `options_and_pin_validation_messages` | 9 | `extensions/{number}/options`, `extensions/{number}/pin` | PATCH /api/v1/extensions/{number}; /api/v1/extensions/{number}/pin |
| `hotdesk.rs` | `the_recording_permission_is_set_from_rest` | 7 | `extensions/{number}`, `extensions/{number}/options` | /api/v1/extensions/{number}; PATCH /api/v1/extensions/{number} |
| `hotdesk.rs` | `extension_writes_and_hot_desks_need_extensions_write` | 7 | `extensions/{number}/options`, `extensions/{number}/pin`, `hot-desks`, `hot-desks/{number}` | PATCH /api/v1/extensions/{number}; /api/v1/extensions/{number}/pin; GET /api/v1/hot-desks; PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `panel_login_writes_astdb_and_the_mirror` | 4 | `hot-desks`, `hot-desks/{number}` | GET /api/v1/hot-desks; PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `close_logins_move_the_user_and_replace_the_occupant` | 2 | `hot-desks/{number}` | PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `panel_login_validation` | 7 | `hot-desks/{number}` | PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `unreachable_asterisk_is_a_clear_error_and_leaves_the_mirror_alone` | 2 | `hot-desks/{number}` | PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `deleting_the_occupant_or_the_desk_frees_the_occupancy` | 3 | `extensions/{number}`, `hot-desks/{number}` | /api/v1/extensions/{number}; PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `changing_hot_desk_frees_the_occupancy` | 3 | `extensions/{number}/options`, `hot-desks/{number}` | PATCH /api/v1/extensions/{number}; PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `concurrent_logins_of_the_same_user_stay_consistent` | 2 | `hot-desks/{number}` | PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `astdb_failing_mid_login_is_reconciled_right_away` | 2 | `hot-desks/{number}` | PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `tenants_with_the_same_desk_number_stay_separate` | 1 | `hot-desks/{number}` | PUT/DELETE /api/v1/hot-desks/{desk}/occupant |
| `hotdesk.rs` | `creating_an_extension_clears_stale_astdb_keys` | 1 | `extensions` | /api/v1/extensions |
| `trunks.rs` | `list_with_elenco_permission_returns_200` | 1 | `trunks` | /api/v1/trunks |
| `trunks.rs` | `list_without_sufficient_permission_returns_403` | 1 | `trunks` | /api/v1/trunks |
| `trunks.rs` | `create_with_scrittura_permission_returns_201_and_triggers_config_regen` | 1 | `trunks` | /api/v1/trunks |
| `trunks.rs` | `create_with_duplicate_name_returns_409` | 2 | `trunks` | /api/v1/trunks |
| `trunks.rs` | `get_unknown_name_returns_404` | 1 | `trunks/{name}` | /api/v1/trunks/{name} (PUT → PATCH) |
| `trunks.rs` | `delete_with_scrittura_permission_removes_trunk` | 2 | `trunks`, `trunks/{name}` | /api/v1/trunks; /api/v1/trunks/{name} (PUT → PATCH) |
| `trunks.rs` | `put_valid_trunk_updates_and_regenerates_config` | 3 | `trunks`, `trunks/{name}` | /api/v1/trunks; /api/v1/trunks/{name} (PUT → PATCH) |
| `trunks.rs` | `put_unknown_trunk_returns_404_and_does_not_regenerate_config` | 2 | `trunks`, `trunks/{name}` | /api/v1/trunks; /api/v1/trunks/{name} (PUT → PATCH) |
| `trunks.rs` | `delete_unknown_trunk_returns_404_and_does_not_regenerate_config` | 2 | `trunks`, `trunks/{name}` | /api/v1/trunks; /api/v1/trunks/{name} (PUT → PATCH) |
| `trunks.rs` | `delete_trunk_used_by_route_returns_409_and_keeps_it` | 1 | `trunks/{name}` | /api/v1/trunks/{name} (PUT → PATCH) |
| `trunks.rs` | aiuto `trunk_json` | 1 | `trunks/{name}` | /api/v1/trunks/{name} (PUT → PATCH) |
| `trunks.rs` | `tls_trunk_round_trip_and_rules` | 6 | `trunks`, `trunks/{name}` | /api/v1/trunks; /api/v1/trunks/{name} (PUT → PATCH) |
| `trunks.rs` | `put_without_transport_keeps_it` | 2 | `trunks`, `trunks/{name}` | /api/v1/trunks; /api/v1/trunks/{name} (PUT → PATCH) |
| `trunks.rs` | `transport_change_keeps_approval` | 2 | `trunks`, `trunks/{name}` | /api/v1/trunks; /api/v1/trunks/{name} (PUT → PATCH) |
| `call_routes.rs` | `outbound_route_crud_regenerates_config_and_notifies_reload` | 8 | `outbound-routes`, `outbound-routes/{name}` | /api/v1/outbound-routes; /api/v1/outbound-routes/{name} (PUT → PATCH) |
| `call_routes.rs` | `inbound_route_crud_regenerates_config_and_notifies_reload` | 6 | `inbound-routes`, `inbound-routes/{name}` | /api/v1/inbound-routes; /api/v1/inbound-routes/{name} (PUT → PATCH) |
| `call_routes.rs` | `invalid_values_and_missing_references_return_422_without_regenerating` | 2 | `inbound-routes`, `outbound-routes` | /api/v1/inbound-routes; /api/v1/outbound-routes |
| `call_routes.rs` | `put_distinguishes_unknown_route_from_missing_trunk` | 4 | `inbound-routes/{name}`, `outbound-routes/{name}` | /api/v1/inbound-routes/{name} (PUT → PATCH); /api/v1/outbound-routes/{name} (PUT → PATCH) |
| `call_routes.rs` | `inbound_route_references_and_duplicate_did_over_http` | 5 | `inbound-routes`, `inbound-routes/{name}` | /api/v1/inbound-routes; /api/v1/inbound-routes/{name} (PUT → PATCH) |
| `call_routes.rs` | `duplicate_priority_and_used_trunk_return_409` | 6 | `outbound-routes`, `outbound-routes/{name}`, `trunks/{name}` | /api/v1/outbound-routes; /api/v1/outbound-routes/{name} (PUT → PATCH); /api/v1/trunks/{name} (PUT → PATCH) |
| `call_routes.rs` | `elenco_lists_but_cannot_write_and_no_session_is_401` | 6 | `inbound-routes`, `outbound-routes`, `outbound-routes/{name}` | /api/v1/inbound-routes; /api/v1/outbound-routes; /api/v1/outbound-routes/{name} (PUT → PATCH) |
| `call_routes.rs` | `ip_trunk_is_created_and_updated_without_credentials` | 11 | `trunks`, `trunks/{name}` | /api/v1/trunks; /api/v1/trunks/{name} (PUT → PATCH) |
| `call_routes.rs` | `trunk_host_is_unique_on_the_platform_when_one_trunk_is_ip` | 5 | `trunks`, `trunks/{name}` | /api/v1/trunks; /api/v1/trunks/{name} (PUT → PATCH) |
| `call_routes.rs` | `extension_outbound_caller_id_is_exposed_and_editable` | 9 | `extensions`, `extensions/{number}` | /api/v1/extensions; /api/v1/extensions/{number} |
| `routing_rules.rs` | `inbound_rules_are_set_and_validated` | 8 | `inbound-routes`, `inbound-routes/{name}`, `inbound-routes/{name}/rules`, `inbound-routes/{name}/rules/order` | /api/v1/inbound-routes; /api/v1/inbound-routes/{name} (PUT → PATCH); /api/v1/inbound-routes/{name}/rules; /api/v1/inbound-routes/{name}/rules/order |
| `routing_rules.rs` | `outbound_rules_are_set_and_validated` | 3 | `outbound-routes/{name}`, `outbound-routes/{name}/rules` | /api/v1/outbound-routes/{name} (PUT → PATCH); /api/v1/outbound-routes/{name}/rules |
| `routing_rules.rs` | `reorder_needs_exactly_the_saved_rules` | 8 | `inbound-routes/{name}`, `inbound-routes/{name}/rules`, `inbound-routes/{name}/rules/order`, `outbound-routes/{name}`, `outbound-routes/{name}/rules`, `outbound-routes/{name}/rules/order` | /api/v1/inbound-routes/{name} (PUT → PATCH); /api/v1/inbound-routes/{name}/rules; /api/v1/inbound-routes/{name}/rules/order; /api/v1/outbound-routes/{name} (PUT → PATCH); /api/v1/outbound-routes/{name}/rules; /api/v1/outbound-routes/{name}/rules/order |
| `routing_rules.rs` | `concurrent_reorders_never_mix` | 4 | `inbound-routes/{name}`, `inbound-routes/{name}/rules`, `inbound-routes/{name}/rules/order` | /api/v1/inbound-routes/{name} (PUT → PATCH); /api/v1/inbound-routes/{name}/rules; /api/v1/inbound-routes/{name}/rules/order |
| `routing_rules.rs` | `tariff_and_limit_of_a_trunk` | 9 | `trunks/{name}`, `trunks/{name}/limit`, `trunks/{name}/tariff` | /api/v1/trunks/{name} (PUT → PATCH); PATCH /api/v1/trunks/{name} (`max_channels`); /api/v1/trunks/{name}/tariff |
| `routing_rules.rs` | `rules_and_tariffs_follow_their_modules` | 8 | `inbound-routes`, `inbound-routes/{name}/rules`, `inbound-routes/{name}/rules/order`, `outbound-routes`, `outbound-routes/{name}/rules`, `outbound-routes/{name}/rules/order`, `trunks/{name}/limit`, `trunks/{name}/tariff` | /api/v1/inbound-routes; /api/v1/inbound-routes/{name}/rules; /api/v1/inbound-routes/{name}/rules/order; /api/v1/outbound-routes; /api/v1/outbound-routes/{name}/rules; /api/v1/outbound-routes/{name}/rules/order; PATCH /api/v1/trunks/{name} (`max_channels`); /api/v1/trunks/{name}/tariff |
| `routing_rules.rs` | `rules_cannot_reach_another_tenant` | 4 | `inbound-routes/{name}/rules`, `outbound-routes/{name}/rules`, `trunks/{name}/tariff` | /api/v1/inbound-routes/{name}/rules; /api/v1/outbound-routes/{name}/rules; /api/v1/trunks/{name}/tariff |
| `routing_rules.rs` | `outbound_fallback_group_is_set_and_validated` | 5 | `outbound-routes/{name}`, `outbound-routes/{name}/fallback` | /api/v1/outbound-routes/{name} (PUT → PATCH); /api/v1/outbound-routes/{name}/fallback |
| `classes.rs` | `class_crud_regenerates_the_config` | 5 | `classes-of-service`, `classes-of-service/{name}` | /api/v1/classes-of-service; /api/v1/classes-of-service/{name} (PUT → PATCH) |
| `classes.rs` | `deleted_route_disappears_from_the_class` | 3 | `classes-of-service`, `classes-of-service/{name}`, `outbound-routes/{name}` | /api/v1/classes-of-service; /api/v1/classes-of-service/{name} (PUT → PATCH); /api/v1/outbound-routes/{name} (PUT → PATCH) |
| `classes.rs` | `class_validation_and_conflicts` | 7 | `classes-of-service`, `classes-of-service/{name}`, `extensions/{number}/options` | /api/v1/classes-of-service; /api/v1/classes-of-service/{name} (PUT → PATCH); PATCH /api/v1/extensions/{number} |
| `classes.rs` | `class_permissions_follow_the_routes_module` | 6 | `classes-of-service`, `classes-of-service/{name}` | /api/v1/classes-of-service; /api/v1/classes-of-service/{name} (PUT → PATCH) |
| `schedules.rs` | `schedule_crud_and_preview` | 7 | `schedules`, `schedules/{name}`, `schedules/{name}/preview` | /api/v1/schedules; /api/v1/schedules/{name} (PUT → PATCH); /api/v1/schedules/{name}/preview |
| `schedules.rs` | `schedule_validation_in_italian` | 6 | `schedules`, `schedules/{name}`, `schedules/{name}/preview` | /api/v1/schedules; /api/v1/schedules/{name} (PUT → PATCH); /api/v1/schedules/{name}/preview |
| `schedules.rs` | `italian_holidays_are_created_once` | 4 | `schedules/italian-holidays`, `schedules/{name}/preview` | /api/v1/schedules/italian-holidays; /api/v1/schedules/{name}/preview |
| `schedules.rs` | `preview_follows_the_daylight_saving_change` | 2 | `schedules`, `schedules/{name}/preview` | /api/v1/schedules; /api/v1/schedules/{name}/preview |
| `schedules.rs` | `deleting_a_schedule_in_use_lists_its_users` | 3 | `schedules`, `schedules/{name}` | /api/v1/schedules; /api/v1/schedules/{name} (PUT → PATCH) |
| `schedules.rs` | `schedule_permissions_follow_the_routes_module` | 8 | `schedules`, `schedules/italian-holidays`, `schedules/{name}`, `schedules/{name}/preview` | /api/v1/schedules; /api/v1/schedules/italian-holidays; /api/v1/schedules/{name} (PUT → PATCH); /api/v1/schedules/{name}/preview |
| `schedules.rs` | `changing_the_tenant_timezone_regenerates` | 7 | `schedules`, `settings/timezone` | /api/v1/schedules; GET/PATCH /api/v1/settings (`timezone`) |
| `schedules.rs` | `schedules_are_isolated_between_tenants` | 8 | `schedules`, `schedules/{name}`, `schedules/{name}/preview` | /api/v1/schedules; /api/v1/schedules/{name} (PUT → PATCH); /api/v1/schedules/{name}/preview |
| `telephony_end_to_end.rs` | `create_two_extensions_generates_config_for_a_call_between_them` | 2 | `extensions` | /api/v1/extensions |
| `telephony_end_to_end.rs` | `full_router_serves_health_login_and_extension_creation_together` | 2 | `extensions` | /api/v1/extensions |
| `voicemail_spool.rs` | `deleting_the_extension_archives_the_box` | 2 | `extensions`, `extensions/{number}` | /api/v1/extensions; /api/v1/extensions/{number} |
| `api_v1_personal.rs` | `link_errors_404_409_422` | 3 | `extensions/linkable-users`, `extensions/{number}/user` | /api/v1/extensions/linkable-users; /api/v1/extensions/{number}/user |
| `api_v1_personal.rs` | `link_to_a_taken_extension_is_409` | 3 | `extensions/{number}`, `extensions/{number}/user` | /api/v1/extensions/{number}; /api/v1/extensions/{number}/user |
| `api_v1_personal.rs` | `link_and_unlink_regenerate_and_audit` | 3 | `extensions/{number}`, `extensions/{number}/user` | /api/v1/extensions/{number}; /api/v1/extensions/{number}/user |
| `api_v1_personal.rs` | `linkable_users_lists_minimal_fields` | 1 | `extensions/linkable-users` | /api/v1/extensions/linkable-users |
| `call_apps_api.rs` | `inbound_routes_accept_the_new_destinations` | 1 | `inbound-routes` | /api/v1/inbound-routes |
| `call_apps_api.rs` | `a_refused_external_identity_is_exposed` | 2 | `outbound-routes-refused-identity`, `trunks/{name}/foreign-cli` | /api/v1/outbound-routes/refused-identity; PATCH /api/v1/trunks/{name} (`accepts_foreign_cli`) |
| `call_apps_api.rs` | `the_language_is_read_and_changed_with_the_settings_permission` | 2 | `settings/language` | GET/PATCH /api/v1/settings (`language`) |
| `call_apps_api.rs` | `the_follow_me_is_set_and_toggled_through_the_api` | 5 | `extensions/{number}/follow-me`, `extensions/{number}/follow-me/active` | /api/v1/extensions/{number}/follow-me; campo `active` di GET / PATCH …/follow-me |
| `call_apps_api.rs` | `the_follow_me_is_readable_with_elenco` | 2 | `extensions/{number}/follow-me`, `extensions/{number}/follow-me/active` | /api/v1/extensions/{number}/follow-me; campo `active` di GET / PATCH …/follow-me |
| `call_services_api.rs` | `filter_requires_extensions_permission` | 2 | `extensions/{number}/secretary-filter` | /api/v1/extensions/{number}/secretary-filter |
| `call_services_api.rs` | `filter_masks_pass_numbers_without_personal_data` | 1 | `extensions/{number}/secretary-filter` | /api/v1/extensions/{number}/secretary-filter |
| `call_services_api.rs` | `tenants_are_isolated` | 2 | `extensions/{number}/secretary-filter` | /api/v1/extensions/{number}/secretary-filter |
| `recordings_api.rs` | `options_follow_the_object_permission` | 10 | `extensions/{number}`, `extensions/{number}/options`, `inbound-routes/{name}`, `inbound-routes/{name}/record`, `outbound-routes/{name}` | /api/v1/extensions/{number}; PATCH /api/v1/extensions/{number}; /api/v1/inbound-routes/{name} (PUT → PATCH); /api/v1/inbound-routes/{name}/record; /api/v1/outbound-routes/{name} (PUT → PATCH) |
| `voicemail_api.rs` | `smtp_password_is_write_only` | 16 | `settings/email-template`, `settings/smtp`, `settings/smtp/test` | /api/v1/settings/email-template; /api/v1/settings/smtp; /api/v1/settings/smtp/test |

## Step 2: end-to-end e demo

### Sezioni di `packaging/test/in-container-test.sh`

«Righe trovate»: righe non commentate che nominano un percorso di 7a (`/$tenant_slug/…`,
`/acme/…`, `/beta/…`, `/$t/…`), comprese quelle in cui il percorso sta solo nel testo del `check`:
è il criterio della spec, che torna su tutte le 26 sezioni e sul preambolo (il grep grezzo del
preflight contava anche righe senza percorso). «`check`»: occorrenze di `check "` o `check '`
nelle righe non commentate della sezione, dall'intestazione `echo "== <id>.` alla successiva; per
la 16o e la 16p comprendono i blocchi «16o (fine)» e «16p (seguito)» (righe 10572-10643). È la
linea di base del Review Focus 2: dopo il Task 8 ogni sezione ha almeno quei `check`.

Legenda della conversione (§23.2): **I** interni (form → JSON; `PUT …/options` → `PATCH` con
`class_of_service`, `max_devices`, `mobile_number`, `hot_desk` sempre presenti; `PUT` dell'interno
→ `PATCH` con `display_name` e `outbound_caller_id: null`; elenco `{"items"}` con `?limit=200`;
`DELETE` 204; 400 → 422), **P** postazioni (`GET /api/v1/hot-desks?limit=200` o il dettaglio,
`PUT`/`DELETE …/occupant`), **T** trunk (`PATCH`, password omettibile; `…/limit` e
`…/foreign-cli` → campi del `PATCH`; `DELETE` 204), **U** rotte in uscita (`PATCH` con `strip`,
`prepend`, `caller_id` espliciti), **E** rotte in entrata (`destination` oggetto; `…/external-class`
→ `PATCH`), **C** classi (`allowed_routes` lista, `[]` esplicito; `DELETE` 204), **O** orari
(`rules: []` esplicito; 409 `in_use` con `error.users`), **S** fuso e lingua (`PATCH
/api/v1/settings`), **M** SMTP e modello (`/api/v1/settings/smtp…`, JSON).

| Sezione | Righe (spec) | Righe trovate | `check` (linea di base) | Risorse | Aiuti definiti nella sezione | Conversione (§23.2) |
|---|---|---|---|---|---|---|
| preambolo | 2 | 2 | — | inbound-routes, trunks | `skip_prepare` (558) | E, T |
| 16c | 22 | 22 | 115 | extensions, inbound-routes, outbound-routes, trunks | — | E, I, T, U |
| 16d | 4 | 4 | 23 | extensions | — | I |
| 16e | 2 | 2 | 29 | extensions | — | I |
| 16g | 19 | 19 | 56 | classes-of-service, extensions, hot-desks, outbound-routes | `desk_occupant` (3045) | C, I, P, U |
| 16h | 27 | 27 | 81 | inbound-routes, outbound-routes, schedules, settings/timezone, trunks | `set_timezone` (3254) | E, O, S, T, U |
| 16i | 25 | 25 | 215 | classes-of-service, extensions, hot-desks, inbound-routes, outbound-routes, trunks | `ca_phone` (3497), `ca_did` (3517), `ca_fm_copy` (3962), `ca_queue_lacks_110` (4061) | C, E, I, P, T, U |
| 16j | 9 | 9 | 268 | extensions, inbound-routes | — | E, I |
| 16k | 12 | 12 | 292 | extensions, inbound-routes, settings/smtp | `vk_ext` (4750), `vk_smtp_test` (5001) | E, I, M |
| 16l | 7 | 7 | 247 | extensions, inbound-routes, outbound-routes | — | E, I, U |
| 16m | 7 | 7 | 134 | extensions, inbound-routes, trunks | `sec_ext` (6474) | E, I, T |
| 16n | 13 | 13 | 131 | extensions, inbound-routes | `bk_admin_ok` (7047), `bk_ext_field` (7051), `bk_route_destination` (7060) | E, I |
| 16o | 10 | 10 | 163 | extensions | — | I |
| 16p | 13 | 13 | 115 | extensions | — | I |
| 16q | 8 | 8 | 178 | extensions | `fq_restore_names` (8766) | I |
| 16r | 24 | 24 | 284 | extensions, outbound-routes, trunks | `tr_ext` (9180), `tr_encryption` (9189), `tr_enc_of` (9192) | I, T, U |
| 16s | 4 | 4 | 184 | extensions | `ts_ext` (10032), `ts_encryption` (10044) | I |
| 16t | 9 | 9 | 244 | extensions, inbound-routes, outbound-routes, schedules | — | E, I, O, U |
| 16u | 21 | 21 | 248 | extensions, inbound-routes, schedules | `pc_link` (11866), `pc_ext_user` (11872), `pc_admin_ok` (12541) | E, I, O |
| 16v | 10 | 10 | 331 | extensions | — | I |
| f4a | 14 | 14 | 108 | extensions | — | I |
| f4b | 7 | 7 | 152 | extensions, inbound-routes | — | E, I |
| f4c | 7 | 7 | 104 | extensions, inbound-routes | — | E, I |
| f4d | 10 | 10 | 165 | extensions, inbound-routes | — | E, I |
| f4e | 4 | 4 | 150 | extensions | — | I |
| f4f | 11 | 11 | 154 | extensions, hot-desks | `f4f_desk_occupant` (17657) | I, P |

Righe per sezione (numeri di riga di `packaging/test/in-container-test.sh` a `af347bf`):

- preambolo: 564 565
- 16c: 2092 2094 2099 2100 2105 2107 2109 2111 2113 2115 2118 2119 2129 2131 2178 2180 2226 2227 2330 2332 2334 2336
- 16d: 2436 2437 2446 2447
- 16e: 2574 2575
- 16g: 3046 3060 3062 3064 3066 3068 3069 3071 3072 3073 3074 3079 3080 3081 3082 3094 3144 3161 3190
- 16h: 3257 3259 3274 3276 3278 3280 3282 3304 3323 3324 3340 3342 3348 3350 3351 3353 3354 3356 3359 3361 3441 3442 3443 3444 3445 3446 3447
- 16i: 3499 3519 3679 3682 3705 3708 3711 3749 3766 3769 3791 3803 3811 3853 3855 3865 3868 3926 3929 3963 3969 4050 4070 4082 4086
- 16j: 4303 4306 4471 4656 4657 4704 4712 4717 4718
- 16k: 4752 5002 5020 5047 5102 5111 5117 5261 5264 5396 5589 5597
- 16l: 5842 5846 5870 5873 5876 6331 6339
- 16m: 6476 6489 6491 6673 6677 6873 6876
- 16n: 7048 7052 7061 7156 7161 7234 7237 7239 7271 7280 7393 7437 7442
- 16o: 7551 7552 7560 7561 7891 7892 7895 7898 10617 10620
- 16p: 8054 8055 8061 8062 8227 8228 8243 8271 8272 8276 8277 8282 10584
- 16q: 8473 8474 8749 8750 8758 8759 8768 8769
- 16r: 9183 9190 9193 9232 9302 9309 9312 9346 9349 9514 9524 9614 9623 9624 9656 9660 9671 9672 9674 9772 9774 9816 9844 9884
- 16s: 10034 10045 10108 10550
- 16t: 11133 11135 11401 11404 11424 11426 11756 11759 11763
- 16u: 11869 11873 12021 12023 12025 12077 12078 12124 12127 12132 12134 12286 12298 12366 12368 12446 12452 12542 12632 12637 12640
- 16v: 12893 12895 12897 12902 12904 12906 13255 13301 13315 13576
- f4a: 13872 13874 13897 13899 13900 13902 13938 14051 14053 14057 14059 14084 14094 14096
- f4b: 14510 14512 14515 14518 14568 14570 14571
- f4c: 15487 15489 15495 15498 15796 15799 15800
- f4d: 16141 16143 16151 16154 16279 16281 16297 16559 16562 16563
- f4e: 16934 16936 17322 17323
- f4f: 17658 17806 17808 17819 17820 17821 17822 18129 18154 18300 18301

Gli aiuti del §23.1 sono tutti definiti una volta, nella sezione indicata (riga fra parentesi).
`ca_queue_lacks_110` tocca anche `/extensions/$x/follow-me` e `/inbound-routes/$x`; `vk_smtp_test`
è l'unico che usa `/settings/smtp/test`.

### Demo: `packaging/dev/demo-provision.sh`

**31 chiamate di 7a, non 18** (scostamento dal §5 e dal §23.3 della spec; Ruling P13): 13
`seed_one`, 14 `seed_put`, 3 `api` dirette e un `curl` diretto (riga 200). `seed_one` e
`seed_put` servono anche a 7b (coda, audio, ring group, IVR, parcheggio, paging, casella vocale):
restano per 7b, accanto nascono le versioni v1 (Task 8).

| Riga | Chiamata di oggi | Forma v1 |
|---|---|---|
| 172 | `seed_one` interno 101 (form) | `GET /api/v1/extensions/101`, se 404 `POST /api/v1/extensions` `{"number","display_name"}` |
| 173 | `seed_one` interno 102 | come sopra |
| 174 | `seed_one` interno 103 | come sopra |
| 177 | `seed_one` trunk `provider_demo` (registrazione) | `GET`/`POST /api/v1/trunks` JSON con `username`, `password` |
| 181 | `seed_one` trunk `ufficio_ip` (`auth_mode=ip`) | `GET`/`POST /api/v1/trunks` JSON |
| 184 | `seed_one` rotta in uscita `esterne` | `GET`/`POST /api/v1/outbound-routes` JSON (`strip` 0) |
| 186 | `seed_one` rotta in entrata `centralino` (destinazione appiattita) | `GET`/`POST /api/v1/inbound-routes` con `destination: {"kind":"queue","number":"800"}` |
| 191 | `seed_one` classe `italia` (`allowed_routes=esterne`) | `GET`/`POST /api/v1/classes-of-service` con `allowed_routes: ["esterne"]` |
| 193 | `seed_one` interno 104 | come la 172 |
| 198 | `api GET /extensions/101` | `GET /api/v1/extensions/101` |
| 200 | `curl` diretto `GET /extensions/101/follow-me` (cerca `"steps"`) | `GET /api/v1/extensions/101/follow-me` (200 con `steps`, 404 senza) |
| 203 | `seed_put` opzioni di 101 (`class_of_service`, `max_devices`, cellulare facoltativo) | `PATCH /api/v1/extensions/101` con i quattro campi presenti (`hot_desk: false`, `mobile_number` o `null`) |
| 205 | `seed_put` opzioni di 104 (`hot_desk=true`) | `PATCH /api/v1/extensions/104` con `hot_desk: true`, `class_of_service: null`, `max_devices: 1`, `mobile_number: null` |
| 206 | `seed_put` PIN di 102 | `PUT /api/v1/extensions/102/pin` `{"pin":"2468"}` |
| 213 | `seed_one` trunk `provider_due` | come la 177 |
| 217 | `api GET /schedules/festivita` | `GET /api/v1/schedules/festivita` |
| 220 | `api POST /schedules/italian-holidays` (form) | `POST /api/v1/schedules/italian-holidays` `{"name":"festivita"}` (201) |
| 225 | `seed_one` orario `ufficio` (JSON) | `GET`/`POST /api/v1/schedules`, stesso corpo |
| 227 | `seed_one` orario `pranzo` (JSON) | come sopra |
| 233 | `seed_one` interno 105 | come la 172 |
| 248 | `seed_put` follow-me di 103 (JSON) | `PUT /api/v1/extensions/103/follow-me`, stesso corpo |
| 250 | `seed_put` follow-me di 103 attivo | `PATCH /api/v1/extensions/103/follow-me` `{"active":true}` |
| 251 | `seed_put` `centralino` (destinazione appiattita) | `PATCH /api/v1/inbound-routes/centralino` con `destination` oggetto |
| 253 | `seed_put` regole di `centralino` | `PUT /api/v1/inbound-routes/centralino/rules`, stesso corpo |
| 255 | `seed_put` listino `provider_demo` | `PUT /api/v1/trunks/provider_demo/tariff`, stesso corpo |
| 257 | `seed_put` listino `provider_due` | come sopra |
| 259 | `seed_put` limite `provider_demo` | `PATCH /api/v1/trunks/provider_demo` `{"max_channels":4}` |
| 260 | `seed_put` gruppo «altrimenti» di `esterne` | `PUT /api/v1/outbound-routes/esterne/fallback`, stesso corpo |
| 262 | `seed_put` regole di `esterne` | `PUT /api/v1/outbound-routes/esterne/rules`, stesso corpo |
| 271 | `seed_put` filtro segretaria di 101 | `PUT /api/v1/extensions/101/secretary-filter`, stesso corpo |
| 273 | `seed_put` filtro segretaria di 101 attivo | `PATCH /api/v1/extensions/101/secretary-filter` `{"active":true}` |

La riga 277 (`/extensions/101/voicemail`) è di 7b e resta su `api`.

## Step 3: valori della f4g

Grep sull'intero `packaging/test/in-container-test.sh` a `af347bf`:

| Valore | Occorrenze | Esito |
|---|---|---|
| `173`, `174` | 0 | liberi |
| `175` | 6, tutte dentro la versione firmware `10.1.175.12` (16q) | libero come interno |
| `5122`, `5124` | 0 | libere |
| `5123` | 1, dentro il numero `551234` (riga 5957) | libera come porta |
| `f4g` (anche `f4gtrunk`, `f4gout`, `f4gin`, `f4gclasse`, `f4gorario`, `f4g-config`, `f4g-lettore`, `f4g_`) | 0 | liberi |
| DID di `f4gin` | `0612000173` non compare (i DID usati sono `0612000001`-`0612000180` sparsi e `0612345678`; `0612000173` no, nemmeno in `packaging/dev`) | scelto **`0612000173`** |

Nessun valore cambia: spec §24 e Valori del piano restano come sono.

## Step 4: fallback delle rotte vecchie

Test usa-e-getta (non committato) sul router completo (`app_router` con `ClientAddr`
127.0.0.1), sessione di un amministratore di `acme` (`tenant-admin`), corpo `{}` con
`Content-Type: application/json`:

| Richiesta | Stato | Corpo |
|---|---|---|
| `GET /acme/percorso-inesistente` | 404 | HTML del pannello (`text/html; charset=utf-8`, 5.444 byte, `<!DOCTYPE html>`), non JSON |
| `POST /acme/percorso-inesistente` | 404 | lo stesso |
| `PUT`, `DELETE`, `PATCH` sullo stesso percorso | 404 | lo stesso |
| `GET /acme/percorso/inesistente/lungo` | 404 | lo stesso |

Nessun rinvio, nessun 405. Atteso di `old_config_routes_gone` (Task 7): ognuna delle 71 rotte
vecchie, con la sessione dell'amministratore, risponde **404 con un corpo che non è JSON** (il
fallback `not_found_response` del pannello). La spec ammette anche 405 o 3xx: con il router di
oggi non succede, ma il test può tenere l'asserzione larga del §19 («mai 2xx, mai JSON»).

## Scostamenti dalla spec

1. **Demo**: 31 chiamate di 7a, non 18 (§5, §23.3). Il Task 8 le converte tutte (Ruling P13).
2. **Mappatura**: un test esistente fissava i valori di prima, `api_v1_core::service_error_mapping`
   (non le rotte, `ApiError::from` diretto). Aggiornato in questo task con i valori del §6.4, che
   la spec cambia di proposito; aggiunte le asserzioni su `field` per `Malformed` e sul messaggio
   per `Unavailable`. Il piano (Step 8) diceva «atteso nessuno».
3. **Fixture comune** (Ruling P8): sta in `tests/it/common/config_v1.rs` ma si dichiara in
   `tests/it/main.rs` con `#[path]` come modulo `crate::config_v1`, non come `common::config_v1`:
   `common/mod.rs` è incluso anche dal binario `ui_server_fn_access`, che non ha i moduli
   `users_service`, `api_v1_users` e `api_v1_bearer` da cui la fixture prende i suoi aiuti.
4. **`declare!`** (Ruling P5): scelta la seconda strada, la macro sta prima dei `pub mod` di
   `api_v1/mod.rs` con i percorsi completi (`yggdrasil_acl::Module::…`), così i moduli nuovi la
   usano senza `inventory::submit!` scritto a mano.
5. **ToSchema** (Ruling P9): anche `ClassOfService` e `Schedule` hanno la derive, con
   `created_at` (un `DateTime` di BSON, non `jiff`) descritto come `Object`; ma le risorse v1 di
   classi e orari sono `services::classes::ClassInfo` e `services::schedules::ScheduleInfo`, tipi
   del server che il Task 5 descrive da sé. Nessun tipo usato nei corpi ha campi `jiff` (l'anteprima
   degli orari dà `jiff::civil::Date`: il Task 5 la rende con un tipo del server a stringhe).
   `TenantSettings` e `SmtpSettings` restano senza derive: la risorsa `Settings` del §14 è un tipo
   a parte (Task 6) e `SmtpSettings` porta il segreto.

## Contratti per i Task 2-6

Tutti nel commit di questo task; i Task 2-6 non toccano `api_v1/mod.rs`, `api_v1/extract.rs`,
`api_v1/page.rs`, `api_v1/error.rs`, `services/config_audit.rs`, `tests/it/main.rs`,
`tests/it/common/`, né `yggdrasil-telephony` (Ruling P2-P9).

### `crates/yggdrasil-server/src/api_v1/mod.rs`

- `pub fn all_routes() -> impl Iterator<Item = &'static V1Route>`: `V1_ROUTES`, poi
  `extensions::ROUTES`, `trunks::ROUTES`, `call_routes::ROUTES`, `classes::ROUTES`,
  `schedules::ROUTES`, `settings::ROUTES`. La usano `mount` (quindi `router` e `probe_router`)
  e gli inventari di `tests/it/api_v1_inventory.rs`.
- `pub fn openapi()`: `ApiDoc::openapi()` più `merge` dei sei `Doc` (stesso ordine), poi
  versione e schemi di sicurezza come prima.
- `macro_rules! declare` definita **prima** dei `pub mod`, con percorsi completi: nei moduli
  nuovi si scrive `declare!(Extensions, Elenco, "api_v1.extensions.list", "GET
  /api/v1/extensions");` (forma a tre argomenti: modulo `Users`). Nessun `use` serve.
- Moduli dichiarati `pub mod`: `extensions`, `trunks`, `call_routes`, `classes`, `schedules`,
  `settings`.

### I sei moduli `crates/yggdrasil-server/src/api_v1/{extensions,trunks,call_routes,classes,schedules,settings}.rs`

Ognuno oggi contiene solo:

```rust
use super::V1Route;
use utoipa::OpenApi;

/// Rotte del modulo.
pub const ROUTES: &[V1Route] = &[];

/// Documento OpenAPI del modulo.
#[derive(OpenApi)]
pub struct Doc;
```

Il task che lo riempie aggiunge le righe a `ROUTES` (stessa forma di `V1_ROUTES`:
`V1Route { method, path, handler: || get(h).route_layer(super::v1_permission(Module::X,
Level::Y)) }`), i percorsi e gli schemi in `#[openapi(paths(...), components(schemas(...)))]`
su `Doc`, e le `declare!`. Gli schemi dei tipi di dominio compaiono nel documento solo quando un
`Doc` li cita o un percorso li usa.

### `crates/yggdrasil-server/src/api_v1/page.rs`

- `pub(crate) fn paginate<T>(items: Vec<T>, key: impl Fn(&T) -> String, query: ListQuery) ->
  Result<ListResponse<T>, ApiError>`. `items` già filtrati e ordinati per `key` in ordine
  lessicale crescente, chiavi uniche; cursore = `Cursor::encode(key(ultima voce))`, presente solo
  se ci sono altre voci; la pagina dopo riparte dalla prima chiave maggiore del cursore (anche se
  quella voce non c'è più). `limit` fuori da 1-200 e cursore illeggibile: 400 `validation` su
  `limit`/`cursor` (da `ListQuery::to_page_request`). Ha `#[allow(dead_code)]` finché nessun
  modulo la usa: chi la usa per primo può toglierlo (riga identica in tutti i task, il merge non
  confligge; se resta, non fa danno).
- Chiavi (Ruling P6): interni `number`, postazioni `desk`, trunk/classi/orari/rotte in entrata
  `name` (le rotte in entrata riordinate nel handler: il dominio le dà per `(trunk, did)`),
  rotte in uscita `format!("{:010}\u{0}{}", priority, name)`, identità rifiutate `route`.
- `ListQuery` non ha i filtri: ogni modulo definisce la sua query (come `PresenceListQuery` in
  `presence.rs`, con `limit`, `cursor` e i filtri come `Option<String>`), la legge con
  `V1Query`, e passa `ListQuery { limit, cursor }` a `paginate`.

### `crates/yggdrasil-server/src/api_v1/error.rs`

- `From<ServiceError> for ApiError`: `Malformed { field, message }` → **422** `validation` con
  `field` e il messaggio; `Unavailable { message }` → **503** `unavailable` con il messaggio.
  Gli altri casi come prima. `ServiceError::status()` (REST di oggi, pannello) non cambia.
- `pub fn ApiError::invalid_field(field: &'static str, message: impl Into<String>) -> Self`:
  422 `validation` con `field` (Ruling P4). Per filtri dell'elenco, `days`/`from`
  dell'anteprima, `PATCH` vuoto (`{}`). `ApiError::validation` resta 400 (JSON rotto, cursore,
  `limit`).

### `crates/yggdrasil-server/src/api_v1/extract.rs`

- `BODY_FIELDS: &[&str]` (82 nomi) e `QUERY_FIELDS: &[&str]` (19 nomi), slice al posto degli
  array a lunghezza fissa (Ruling P3). Nomi aggiunti in fondo (l'attribuzione di prima non
  cambia):
  - corpo: `number`, `outbound_caller_id`, `encryption`, `class_of_service`, `max_devices`,
    `mobile_number`, `hot_desk`, `can_record_sounds`, `record_mode`, `record_on_demand`,
    `allowed_networks`, `pin`, `user_id`, `initial_ring_s`, `steps`, `confirm_external`,
    `secretaries`, `strategy`, `ring_seconds`, `pass_numbers`, `pass_extensions`, `no_answer`,
    `host`, `port`, `auth_mode`, `caller_id`, `transport`, `max_channels`,
    `accepts_foreign_cli`, `tariff`, `pattern`, `strip`, `prepend`, `trunk`, `rules`, `trunks`,
    `did`, `destination`, `external_class`, `enabled`, `announce`, `announce_sound`,
    `allowed_routes`, `timezone`, `language`, `default_country`, `cdr_retention_months`,
    `mask_external_names`, `cdr_default_path_view`, `security`, `user`, `subject`, `body`
    (già presenti prima: `display_name`, `password`, `active`, `name`, `description`,
    `priority`, `extension`, `username`, …);
  - query: `hot_desk`, `class_of_service`, `occupied`, `auth_mode`, `trunk`, `did`, `days`
    (`q`, `from`, `limit`, `cursor` c'erano già).
- Campo sconosciuto con `deny_unknown_fields`: `field` è il primo nome noto del messaggio
  «expected one of», non il campo sconosciuto. I test asseriscono 422 `validation`, non il
  `field` (Ruling P16).

### `crates/yggdrasil-server/src/services/config_audit.rs` (registrato in `services/mod.rs`)

- `pub enum ConfigAction` (`Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord`), 44
  varianti, una per azione del §17.2: `ExtensionCreate`, `ExtensionUpdate`, `ExtensionDelete`,
  `ExtensionPinSet`, `ExtensionPinClear`, `ExtensionSipPassword`, `ExtensionFollowMe`,
  `ExtensionFollowMeDelete`, `ExtensionFollowMeActive`, `ExtensionSecretaryFilter`,
  `ExtensionSecretaryFilterDelete`, `ExtensionSecretaryFilterActive`, `ExtensionUserLink`,
  `ExtensionUserUnlink`, `HotDeskLogin`, `HotDeskLogout`, `TrunkCreate`, `TrunkUpdate`,
  `TrunkDelete`, `TrunkTariff`, `OutboundRouteCreate`, `OutboundRouteUpdate`,
  `OutboundRouteDelete`, `OutboundRouteRules`, `OutboundRouteRulesOrder`,
  `OutboundRouteFallback`, `OutboundRouteRecord`, `InboundRouteCreate`, `InboundRouteUpdate`,
  `InboundRouteDelete`, `InboundRouteRules`, `InboundRouteRulesOrder`, `InboundRouteRecord`,
  `ClassOfServiceCreate`, `ClassOfServiceUpdate`, `ClassOfServiceDelete`, `ScheduleCreate`,
  `ScheduleUpdate`, `ScheduleDelete`, `SettingsUpdate`, `SettingsSmtp`, `SettingsSmtpDelete`,
  `SettingsSmtpTest`, `SettingsEmailTemplate`. Il soggetto atteso è scritto sulla variante.
- `pub const ConfigAction::ALL: [ConfigAction; 44]`, `pub fn as_str(self) -> &'static str`
  (`"extension.create"`, …, `"settings.email_template"`; i due del legame riusano
  `audit::EXTENSION_USER_LINK`/`EXTENSION_USER_UNLINK`).
- `pub async fn record(ctx: &TenantContext, actor: &str, action: ConfigAction, subject: &str)`:
  scrive con `services::audit::record`; un errore va in `tracing::error!`, mai al chiamante.
  `actor` = `V1Caller::audit_name()`.
- `ExtensionUserLink`/`ExtensionUserUnlink`: le scrive già `services::extensions::set_user_link`;
  il handler del Task 2 **non** le ripete.
- Nessun Task 2-6 aggiunge varianti (Ruling P7): una mancante va corretta sul branch principale.

### `yggdrasil-telephony` (feature `openapi`)

- `Cargo.toml`: `utoipa = { workspace = true, optional = true }`, `[features] openapi =
  ["dep:utoipa"]`; `yggdrasil-server` la attiva (`features = ["openapi"]`). Nel `Cargo.lock`
  cambia solo l'elenco delle dipendenze di `yggdrasil-telephony` (`+ "utoipa"`).
- `#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]` su:
  - `route.rs`: `TrunkStrategy`, `TrunkGroup`, `OutboundConditions`, `OutboundRule`,
    `InboundRule`, `DestinationKind`, `Destination`;
  - `voicemail.rs`: `Greeting` (campo di `Destination`);
  - `recording.rs`: `RecordOption`, `ExtensionRecordMode`;
  - `sip_tls.rs`: `Encryption`, `TrunkTransport`;
  - `trunk.rs`: `TrunkAuthMode`, `TrunkApproval`, `TariffLine`;
  - `schedule.rs`: `ScheduleRule`, `TimeRange`, `Day`, `WeekdaySpec`, `DateSpec`, `DateRange`,
    `Schedule` (`created_at` come `Object`);
  - `follow_me.rs`: `FollowMe`, `FollowMeStep`;
  - `secretary_filter.rs`: `SecretaryFilter`, `FilterStrategy`, `FilterExit`;
  - `settings.rs`: `DefaultPathView`, `SystemLanguage`, `SmtpSecurity`, `EmailTemplate`;
  - `class_of_service.rs`: `ClassOfService` (`created_at` come `Object`).
- I tipi del server (`ExtensionInfo`, `TrunkInfo`, `OutboundRouteInfo`, `InboundRouteInfo`,
  `RefusedIdentity`, `DeskStatus`, `ClassInfo`, `ScheduleInfo`, `SmtpView`, `SmtpInput`,
  `FollowMeInput`, `SecretaryFilterInput`) non hanno `ToSchema`: ognuno sta nel file di
  servizio di un solo task, che lo deriva (o fa il suo tipo v1) da sé.
- `openapi()` di oggi non pubblica nessuno di questi schemi (verificato: 87 schemi e 49 percorsi
  come prima).

### Test: `crates/yggdrasil-server/tests/it/`

- `main.rs` registra già `api_v1_extensions`, `api_v1_trunks`, `api_v1_call_routes`,
  `api_v1_classes_schedules`, `api_v1_settings` (file con il solo commento del modulo) e
  `config_v1` (`#[path = "common/config_v1.rs"]`). I Task 2-6 non toccano `main.rs`; il Task 7
  registra il suo `api_v1_config_inventory`.
- `api_v1_inventory.rs` usa `all_routes()` al posto di `V1_ROUTES` in tutti gli inventari; test
  nuovo `all_routes_contains_v1_routes`.
- Fixture comune `crate::config_v1` (Ruling P8 e P1):
  - `pub(crate) async fn config_fixture() -> ConfigFx`: `acme` da `users_service::fixture()`
    (MongoDB del pool, cartella della configurazione, ruoli, utenti, telefonia) più `beta`
    attivo con le stesse migrazioni.
  - `ConfigFx { pub fx: users_service::Fx, pub beta: TenantContext }` con `state() ->
    &AppState`, `acme() -> &TenantContext`, `router() -> Router` (v1 sullo stato di adesso:
    ricostruirlo dopo `cfx.fx.state.hotdesk.backend = Some(...)`), `session(username, roles)
    -> Auth`, `admin() -> (String /* user_id = attore */, Auth)` (nome utente unico, si può
    chiamare più volte), `app(name, grants) -> App`, `audit(action) -> Vec<AuditEntry>`,
    `audit_all() -> Vec<AuditEntry>`.
  - `pub(crate) struct App { pub id, pub actor /* "applicazione:<id>" */, pub auth }`.
  - `pub(crate) enum Auth { None, Cookie(String), Bearer(String) }`.
  - `pub(crate) struct Reply { pub status, pub headers, pub body: Value }` con `code()`,
    `field()`, `users()`.
  - `pub(crate) async fn send(router, method, uri, &Auth, Option<Value>) -> Reply` e
    `send_raw(router, method, uri, &Auth, headers: &[(&str, &str)], Option<String>)` (per
    `Yggdrasil-Tenant` e JSON rotto).
  - `pub(crate) async fn reload_notified(&AppState) -> bool` (200 ms): per «nessuna notifica».
  - `pub(crate) struct ReloadCounter` con `async fn start(&AppState) -> Self` (scarta la
    notifica rimasta, ascolta prima di tornare) e `async fn settled(&self) -> usize` (dopo 200
    ms): per `patch_one_reload`, `assert_eq!(counter.settled().await, 1)`. Conta due notifiche
    di fila come due (provato da `config_v1::config_fixture_works`).
