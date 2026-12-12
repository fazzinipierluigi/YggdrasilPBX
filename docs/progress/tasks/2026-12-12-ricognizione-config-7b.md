# Ricognizione della configurazione del tenant, parte b (Fase 4, pezzo 7b, Task 1)

Data: 2026-12-12. Spec: `docs/superpowers/specs/2026-12-12-phase4-tenant-config-b-design.md`
(§6, §19.2, §21, §24-§26). Piano: `docs/superpowers/plans/2026-12-12-phase4-tenant-config-b.md`,
Task 1. Base: `7fc8891`; i numeri di riga sono quelli di `7fc8891`.

Metodo: tipi di dominio e servizi con codebase-memory e lettura dei sorgenti; letterali, test e
script con grep e con tre script usa-e-getta (non committati) che contano per funzione di test,
per sezione e per chiamata.

## Esito in breve

| Voce | Esito |
|---|---|
| Test Rust (Step 1) | i 9 file del §24 confermati; **749** righe con `assert` in tutto, uguali alla spec file per file; 43 funzioni (41 test e 2 aiuti) chiamano rotte di 7b, 5 test elencano `PermissionDeclaration` vecchie di 7b, 1 test (`api_v1_settings`) ne asserisce l'assenza dall'OpenAPI; nessun altro file monta i router di 7b (solo `app.rs` nei sorgenti) |
| End-to-end (Step 2) | le righe del §25.1 tornano tutte (righe non commentate con un percorso di 7b, falsi positivi compresi); **98** chiamate di 7b (93 righe di richiesta più 5 chiamate di `ca_upload`), 5 restano sulle rotte del pannello; nessun aiuto dell'intestazione usa percorsi di 7b, 11 aiuti di sezione sì |
| Filtri OpenAPI | f4a riga 13904 (esclusione per prefissi, aggiungere i 9 prefissi di 7b); f4g riga 18604 (confronto esatto, togliere `/api/v1/extensions/{number}/voicemail` e `/api/v1/settings/recordings*`) |
| Demo (Step 2) | **9** chiamate di 7b, come la spec |
| Dipendenze (Step 3) | una sola mancante: **`[16k]=16i`** (la 16k carica `/root/benvenuto.wav`, creato dalla 16i) |
| Valori f4h (Step 4) | 182, 184, 5125-5128, 731-737, 831, 862 e `f4h*` liberi; DID scelto **`0612000182`** |
| Comportamenti (Step 4) | ordini degli elenchi fissati (tutti per chiave, messaggi e registrazioni a parte); `lock` su una sala vuota: **404 `not_found`** con ARI collegata (503 senza); due testi di libreria da sostituire (decodifica dell'audio, errori di ARI) |
| Contratti per i Task 2-5 | in fondo |

## Step 1: test Rust

### Linea di base delle asserzioni

`grep -c 'assert' crates/yggdrasil-server/tests/it/<file>.rs` a `7fc8891`. Dopo la conversione
(Task 6) il conteggio di ogni file, più quello delle asserzioni spostate nei file `api_v1_*` nuovi,
non può scendere (Review Focus 4).

| File | `assert` | Test che toccano 7b / test del file | Elenca `PermissionDeclaration` vecchie | Router di 7b montati | Conversione |
|---|---|---|---|---|---|
| `call_apps_api.rs` | 143 | 8 / 37 | sì, `every_new_route_declares_its_permission` (23 rotte di 7b) | `sounds`, `ivrs`, `ring_groups`, `queues` | v1 |
| `call_services_api.rs` | 127 | 9 / 11 | sì, `every_new_route_declares_its_permission` (11) | `parking`, `paging` | v1 |
| `conferences_api.rs` | 81 | 5 / 6 (più l'aiuto `create`) | sì, `every_new_route_declares_its_permission` (12) | `conferences`, `voicemail::rest` | v1; `cross_tenant_is_404` prova anche l'ascolto di un messaggio (pannello) |
| `queues.rs` | 21 | 9 / 12 | no | `queues` | v1 |
| `recordings_api.rs` | 100 | 8 / 8 | no | `recordings::rest`, `queues`, `conferences` | v1; ascolto e download restano sulle rotte del pannello |
| `voicemail_api.rs` | 129 | 6 / 7 (più l'aiuto `enable_box`) | sì, `every_new_route_declares_its_permission` (8) | `voicemail::rest` | v1; ascolto e download del pannello restano |
| `telephony_end_to_end.rs` | 15 | 0 / 2 | no | `queues` (solo montato in `full_router`, riga 58; nessuna chiamata) | tolto il `merge`: la v1 è già montata |
| `api_v1_config_inventory.rs` | 9 | 1 / 3 (`no_old_declarations`, righe 242-245; elenco `RESERVED_FOR_7B` righe 114-115) | sì, i 4 percorsi riservati a 7b | nessuno | controllo positivo (§21) |
| `api_v1_settings.rs` | 124 | 1 / 16 (riga 846) | no | nessuno | asserzione rovesciata |
| **Totale** | **749** | | 5 test | | |

Nessun altro file di `tests/` monta i router di 7b: nei sorgenti li monta solo `src/app.rs`
(righe 48-56). Gli altri file che il grep dei percorsi trova sono falsi positivi: pagine del
pannello `/acme/admin/…` (`ui_call_apps`, `ui_calls_platform`, `ui_extensions_queues`,
`ui_manage_pages`, `ui_trunks_routes`, `ui_voicemail` riga 902), percorsi di file
(`backup_archive`, `backup_ops`, `call_services_conference`), percorsi di ARI finti
(`services_fake/mod.rs`); `ui_recordings` (righe 350-396) e `ui_voicemail` (riga 836) provano
i link del pannello, che restano.

### Test per test

Percorsi normalizzati (`{name}`, `{number}`, `{id}`) dai letterali e dalle stringhe di `format!`
(anche `format!("{base}/…")`, colonna «`format!`»); «Chiamate» conta i percorsi del corpo della
funzione, «`assert`» le righe con `assert` della funzione. Le liste di `PermissionDeclaration`
sono nella tabella precedente, non qui. Ascolto e download (colonna «Rotte v1»: «rotta del
pannello») restano sulle rotte del pannello: i test li provano con la sessione come oggi.

| File | Test (riga) | Chiamate | `format!` | `assert` | Rotte di oggi | Rotte v1 |
|---|---|---|---|---|---|---|
| `call_apps_api.rs` | `new_endpoints_follow_their_module_and_tenant` (502) | 7 | 0 | 5 | `ivrs`, `ivrs/{name}`, `queues/{number}/agents/{extension}/login`, `ring-groups`, `ring-groups/{name}`, `sounds`, `sounds/{name}` | /api/v1/ivrs; /api/v1/ivrs/{name} (PUT → PATCH); POST /api/v1/queues/{number}/agents/{extension}/login (204); /api/v1/ring-groups; /api/v1/ring-groups/{name} (PUT → PATCH); /api/v1/sounds; /api/v1/sounds/{name} (PUT form → PATCH) |
| `call_apps_api.rs` | `upload_wav_and_mp3_converts_and_saves_the_duration` (630) | 1 | 0 | 5 | `sounds` | /api/v1/sounds |
| `call_apps_api.rs` | `an_invalid_upload_is_422_and_keeps_the_previous_file` (664) | 3 | 0 | 5 | `sounds`, `sounds/{name}/file` | /api/v1/sounds; /api/v1/sounds/{name}/file (PUT grezzo); lettore del pannello invariato |
| `call_apps_api.rs` | `an_oversize_upload_is_413` (711) | 2 | 0 | 3 | `sounds` | /api/v1/sounds |
| `call_apps_api.rs` | `the_file_is_the_converted_wav_of_the_right_tenant` (748) | 4 | 0 | 8 | `sounds`, `sounds/{name}/file` | /api/v1/sounds; /api/v1/sounds/{name}/file (PUT grezzo); lettore del pannello invariato |
| `call_apps_api.rs` | `deleting_a_used_sound_is_409_with_the_list` (807) | 2 | 0 | 3 | `ivrs`, `sounds/{name}` | /api/v1/ivrs; /api/v1/sounds/{name} (PUT form → PATCH) |
| `call_apps_api.rs` | `ivr_and_ring_group_crud` (860) | 8 | 0 | 8 | `ivrs`, `ivrs/{name}`, `ring-groups`, `ring-groups/{name}` | /api/v1/ivrs; /api/v1/ivrs/{name} (PUT → PATCH); /api/v1/ring-groups; /api/v1/ring-groups/{name} (PUT → PATCH) |
| `call_services_api.rs` | `crud_requires_module_permissions` (317) | 19 | 0 | 19 | `page-groups`, `page-groups/{name}`, `parking-lots`, `parking-lots/{name}`, `parking-lots/{name}/live` | /api/v1/page-groups; /api/v1/page-groups/{name} (PUT → PATCH); /api/v1/parking-lots; /api/v1/parking-lots/{name} (PUT → PATCH); /api/v1/parking-lots/{name}/live |
| `call_services_api.rs` | `invalid_values_are_422` (492) | 3 | 0 | 3 | `page-groups`, `parking-lots`, `parking-lots/{name}` | /api/v1/page-groups; /api/v1/parking-lots; /api/v1/parking-lots/{name} (PUT → PATCH) |
| `call_services_api.rs` | `write_regenerates_and_reloads` (554) | 5 | 0 | 15 | `page-groups`, `page-groups/{name}`, `parking-lots`, `parking-lots/{name}` | /api/v1/page-groups; /api/v1/page-groups/{name} (PUT → PATCH); /api/v1/parking-lots; /api/v1/parking-lots/{name} (PUT → PATCH) |
| `call_services_api.rs` | `number_collision_is_409` (623) | 8 | 0 | 8 | `page-groups`, `parking-lots`, `parking-lots/{name}` | /api/v1/page-groups; /api/v1/parking-lots; /api/v1/parking-lots/{name} (PUT → PATCH) |
| `call_services_api.rs` | `shrink_or_delete_with_calls_is_refused_with_slots` (736) | 7 | 0 | 14 | `parking-lots`, `parking-lots/{name}` | /api/v1/parking-lots; /api/v1/parking-lots/{name} (PUT → PATCH) |
| `call_services_api.rs` | `live_shows_slot_caller_and_remaining` (840) | 4 | 0 | 19 | `parking-lots`, `parking-lots/{name}/live` | /api/v1/parking-lots; /api/v1/parking-lots/{name}/live |
| `call_services_api.rs` | `live_masks_numbers_without_personal_data` (934) | 3 | 0 | 8 | `parking-lots`, `parking-lots/{name}/live` | /api/v1/parking-lots; /api/v1/parking-lots/{name}/live |
| `call_services_api.rs` | `tenants_are_isolated` (1173) | 15 | 0 | 14 | `page-groups`, `page-groups/{name}`, `parking-lots`, `parking-lots/{name}`, `parking-lots/{name}/live` | /api/v1/page-groups; /api/v1/page-groups/{name} (PUT → PATCH); /api/v1/parking-lots; /api/v1/parking-lots/{name} (PUT → PATCH); /api/v1/parking-lots/{name}/live |
| `conferences_api.rs` | aiuto `create` (219) | 1 | 1 | 1 | `conference-rooms` | /api/v1/conference-rooms |
| `conferences_api.rs` | `room_get_never_returns_pins` (246) | 10 | 0 | 17 | `conference-rooms`, `conference-rooms/{number}` | /api/v1/conference-rooms; /api/v1/conference-rooms/{number} (PUT → PATCH) |
| `conferences_api.rs` | `live_view_masks_numbers` (343) | 4 | 0 | 17 | `conference-rooms/{number}/live` | /api/v1/conference-rooms/{number}/live |
| `conferences_api.rs` | `mute_kick_need_write` (433) | 11 | 10 | 18 | `conference-rooms/{number}`, `conference-rooms/{number}/end`, `conference-rooms/{number}/lock`, `conference-rooms/{number}/participants/{channel}/{command}`, `conference-rooms/{number}/{command}` | /api/v1/conference-rooms/{number} (PUT → PATCH); POST /api/v1/conference-rooms/{number}/end (204); POST /api/v1/conference-rooms/{number}/lock (204); POST /api/v1/conference-rooms/{number}/participants/{channel}/{mute,unmute,kick} (204); POST /api/v1/conference-rooms/{number}/{lock,unlock,end} (204) |
| `conferences_api.rs` | `cross_tenant_is_404` (572) | 13 | 2 | 10 | `conference-rooms`, `conference-rooms/{number}`, `conference-rooms/{number}/end`, `conference-rooms/{number}/live`, `conference-rooms/{number}/participants/{channel}/kick`, `conference-rooms/{number}/participants/{channel}/mute`, `voicemail-boxes`, `voicemail-boxes/{number}/messages`, `voicemail-boxes/{number}/messages/{folder}/{index}/{id}`, `voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio` | /api/v1/conference-rooms; /api/v1/conference-rooms/{number} (PUT → PATCH); POST /api/v1/conference-rooms/{number}/end (204); /api/v1/conference-rooms/{number}/live; POST …/participants/{channel}/kick (204); POST …/participants/{channel}/mute (204); /api/v1/voicemail-boxes (`items`); /api/v1/voicemail-boxes/{number}/messages (`items`, per `id`); DELETE /api/v1/voicemail-boxes/{number}/messages/{id}; rotta del pannello (resta); v1 …/messages/{id}/audio in più |
| `queues.rs` | `list_with_elenco_permission_returns_200` (86) | 1 | 0 | 1 | `queues` | /api/v1/queues (form → JSON, `members` lista) |
| `queues.rs` | `list_without_sufficient_permission_returns_403` (123) | 1 | 0 | 1 | `queues` | /api/v1/queues (form → JSON, `members` lista) |
| `queues.rs` | `create_with_scrittura_permission_returns_201_and_triggers_config_regen` (160) | 1 | 0 | 3 | `queues` | /api/v1/queues (form → JSON, `members` lista) |
| `queues.rs` | `create_with_duplicate_number_returns_409` (217) | 2 | 0 | 2 | `queues` | /api/v1/queues (form → JSON, `members` lista) |
| `queues.rs` | `get_unknown_number_returns_404` (277) | 1 | 0 | 1 | `queues/{number}` | /api/v1/queues/{number} (PUT form → PATCH; DELETE 204) |
| `queues.rs` | `update_with_scrittura_permission_replaces_members` (314) | 2 | 0 | 3 | `queues`, `queues/{number}` | /api/v1/queues (form → JSON, `members` lista); /api/v1/queues/{number} (PUT form → PATCH; DELETE 204) |
| `queues.rs` | `delete_with_scrittura_permission_removes_queue` (385) | 2 | 0 | 1 | `queues`, `queues/{number}` | /api/v1/queues (form → JSON, `members` lista); /api/v1/queues/{number} (PUT form → PATCH; DELETE 204) |
| `queues.rs` | `create_with_number_of_existing_extension_returns_409_without_config_regen` (438) | 1 | 0 | 2 | `queues` | /api/v1/queues (form → JSON, `members` lista) |
| `queues.rs` | `create_with_reserved_number_new_returns_400_and_does_not_touch_config` (494) | 1 | 0 | 3 | `queues` | /api/v1/queues (form → JSON, `members` lista) |
| `recordings_api.rs` | `list_needs_call_recordings_read` (309) | 8 | 0 | 8 | `recordings`, `recordings/{id}`, `recordings/{id}/audio`, `recordings/{id}/download`, `settings/recordings` | /api/v1/recordings (`items`/`next_cursor`, date RFC 3339); /api/v1/recordings/{id}; rotta del pannello (resta); v1 `/api/v1/recordings/{id}/audio` in più; rotta del pannello (resta); /api/v1/settings/recordings (PUT → PATCH; `dry_run` → GET …/retention-preview) |
| `recordings_api.rs` | `list_masks_numbers_without_personal_data` (356) | 7 | 0 | 10 | `recordings`, `recordings/{id}` | /api/v1/recordings (`items`/`next_cursor`, date RFC 3339); /api/v1/recordings/{id} |
| `recordings_api.rs` | `listening_is_audited_without_numbers` (411) | 4 | 0 | 17 | `recordings/{id}/audio`, `recordings/{id}/download` | rotta del pannello (resta); v1 `/api/v1/recordings/{id}/audio` in più; rotta del pannello (resta) |
| `recordings_api.rs` | `delete_needs_write_and_keeps_the_cdr_step` (474) | 4 | 0 | 9 | `recordings/{id}` | /api/v1/recordings/{id} |
| `recordings_api.rs` | `missing_file_gives_404_not_500` (564) | 4 | 0 | 6 | `recordings`, `recordings/{id}/audio`, `recordings/{id}/download` | /api/v1/recordings (`items`/`next_cursor`, date RFC 3339); rotta del pannello (resta); v1 `/api/v1/recordings/{id}/audio` in più; rotta del pannello (resta) |
| `recordings_api.rs` | `retention_preview_counts_what_will_be_deleted` (596) | 7 | 0 | 12 | `recordings`, `settings/recordings` | /api/v1/recordings (`items`/`next_cursor`, date RFC 3339); /api/v1/settings/recordings (PUT → PATCH; `dry_run` → GET …/retention-preview) |
| `recordings_api.rs` | `options_follow_the_object_permission` (673) | 10 | 0 | 30 | `conference-rooms/{number}`, `queues/{number}`, `queues/{number}/settings`, `recordings` | /api/v1/conference-rooms/{number} (PUT → PATCH); /api/v1/queues/{number} (PUT form → PATCH; DELETE 204); PATCH /api/v1/queues/{number}; /api/v1/recordings (`items`/`next_cursor`, date RFC 3339) |
| `recordings_api.rs` | `cross_tenant_is_404` (969) | 9 | 0 | 7 | `recordings`, `recordings/{id}`, `recordings/{id}/audio`, `recordings/{id}/download` | /api/v1/recordings (`items`/`next_cursor`, date RFC 3339); /api/v1/recordings/{id}; rotta del pannello (resta); v1 `/api/v1/recordings/{id}/audio` in più; rotta del pannello (resta) |
| `voicemail_api.rs` | aiuto `enable_box` (230) | 1 | 0 | 1 | `extensions/{number}/voicemail` | /api/v1/extensions/{number}/voicemail (PUT → PATCH) |
| `voicemail_api.rs` | `box_get_never_returns_the_pin` (265) | 8 | 0 | 20 | `extensions/{number}/voicemail` | /api/v1/extensions/{number}/voicemail (PUT → PATCH) |
| `voicemail_api.rs` | `box_options_of_the_extension_are_saved_and_generated` (382) | 1 | 0 | 20 | `extensions/{number}/voicemail` | /api/v1/extensions/{number}/voicemail (PUT → PATCH) |
| `voicemail_api.rs` | `messages_list_masks_caller_without_personal_data` (474) | 6 | 0 | 22 | `voicemail-boxes`, `voicemail-boxes/{number}/messages` | /api/v1/voicemail-boxes (`items`); /api/v1/voicemail-boxes/{number}/messages (`items`, per `id`) |
| `voicemail_api.rs` | `listening_needs_personal_data_and_is_audited` (581) | 7 | 6 | 18 | `voicemail-boxes/{number}/messages`, `voicemail-boxes/{number}/messages/{folder}/{index}/{id}`, `voicemail-boxes/{number}/messages/{folder}/{index}/{id}/audio`, `voicemail-boxes/{number}/messages/{folder}/{index}/{id}/download`, `voicemail-boxes/{number}/messages/{folder}/{index}/{id}/{action}` | /api/v1/voicemail-boxes/{number}/messages (`items`, per `id`); DELETE /api/v1/voicemail-boxes/{number}/messages/{id}; rotta del pannello (resta); v1 …/messages/{id}/audio in più; rotta del pannello (resta); rotte del pannello audio/download (restano) |
| `voicemail_api.rs` | `delete_needs_write` (667) | 4 | 2 | 10 | `voicemail-boxes/{number}/messages`, `voicemail-boxes/{number}/messages/{folder}/{index}/{id}`, `voicemail-boxes/{number}/messages/{folder}/{index}/{id}/folder` | /api/v1/voicemail-boxes/{number}/messages (`items`, per `id`); DELETE /api/v1/voicemail-boxes/{number}/messages/{id}; PATCH /api/v1/voicemail-boxes/{number}/messages/{id} |

## Step 2: end-to-end e demo

### Sezioni di `packaging/test/in-container-test.sh`

«Righe»: righe non commentate che nominano un percorso di 7b (grep di `/(sounds|ivrs|ring-groups|
page-groups|parking-lots|conference-rooms|voicemail-boxes|recordings|queues|settings/recordings)` e
`/extensions/<n>/voicemail`), comprese quelle in cui il percorso sta solo nel testo del `check` o è
un percorso di file: è il criterio della spec, che torna su tutte le sezioni. Le righe commentate
(una nella 16i, una nella 16k, due nella 16l, fra cui la 6190) non contano. «Chiamate»: richieste REST di 7b, cioè
le righe con `api`, `api_json` o `curl` verso `/<tenant>/<famiglia>` (dentro la sezione o dentro un
suo aiuto) più le chiamate di `ca_upload` (un `POST /sounds` multipart ciascuna). «`check`»:
occorrenze di `check "` o `check '` nelle righe non commentate della sezione, dall'intestazione
`echo "== <id>.` alla successiva; la 16p comprende il blocco «16p (seguito)» (righe 10678-10712).
È la linea di base del Review Focus 4: dopo il Task 7 ogni sezione ha almeno quei `check`.

| Sezione | Righe (spec) | Righe trovate | Chiamate | Restano sul pannello | `check` (linea di base) | Aiuti della sezione con percorsi di 7b | Falsi positivi |
|---|---|---|---|---|---|---|---|
| 16d | 2 | 2 | 0 | 0 | 23 | — | 2447, 2448: pagine `/acme/admin/queues` (restano) |
| 16f | 2 | 2 | 1 | 0 | 46 | — | — |
| 16i | 28 | 28 | 15 (13 righe + `ca_upload` 2) | 0 | 218 | `ca_upload` (3579), `ca_live_paused` (3937), `ca_sound_field` (3974) | 3542, 3626, 3645, 3979 (file dei suoni), 4100 (`queues.conf`) |
| 16j | 15 | 15 | 9 | 0 | 270 | `sv_live` (4194), `sv_live_show` (4198) | — |
| 16k | 33 | 33 | 28 (27 righe + `ca_upload` 1) | 0 | 296 | `vk_box` (4871), `vk_live` (4877), `vk_live_show` (4890), `vk_channel` (4895), `vk_rows` (5415) | — |
| 16l | 53 | 53 | 29 (28 righe + `ca_upload` 1) | 5 (6267, 6275, 6278, 6281, 6290) | 248 | `rec_fetch` (5874), `rec_expired_gone` (6399) | 5740, 5743 (file), 6196, 6225, 6249, 6250 (`/recordings/live/…` di ARI) |
| 16n | 6 | 6 | 5 (4 righe + `ca_upload` 1) | 0 | 131 | — | 7019 (file del suono) |
| 16p | 4 | 4 | 2 | 0 | 115 | — | — |
| 16u | 3 | 3 | 2 | 0 | 248 | — | — |
| f4d | 1 | 1 | 1 | 0 | 165 | — | — |
| f4f | 11 | 11 | 6 | 0 | 154 | — | — |
| f4a | — | 0 | 0 | 0 | 108 | — | filtro dell'OpenAPI, sotto |
| f4g | — | 0 | 0 | 0 | 98 | — | filtro dell'OpenAPI, sotto |
| **Totale** | **158** | **158** | **98** | **5** | | | |

Funzioni d'aiuto dell'**intestazione** (prima della sezione 1, riga 1089) che usano percorsi di
7b: **nessuna**. Gli aiuti con percorsi di 7b sono tutti di sezione (colonna sopra) e
`skip_section` li lascia definiti; `ca_upload` della 16i è usato anche da 16k (5332), 16l (5915)
e 16n (7263).

Righe per sezione (numeri di riga a `7fc8891`):

- 16d: 2447 2448
- 16f: 2978 2980
- 16i: 3542 3581 3626 3636 3638 3645 3650 3651 3652 3654 3655 3657 3658 3660 3827 3829 3869 3871 3938 3942 3943 3975 3979 3988 3989 4084 4091 4100
- 16j: 4195 4199 4363 4365 4366 4368 4369 4371 4372 4374 4732 4734 4750 4793 4794
- 16k: 4872 4878 4891 4896 5090 5096 5151 5236 5240 5314 5333 5334 5336 5337 5339 5416 5424 5426 5471 5473 5550 5553 5556 5560 5569 5595 5597 5598 5610 5626 5645 5689 5690
- 16l: 5740 5743 5875 5916 5943 5945 5946 5948 5951 5952 5953 5955 5988 5989 6010 6012 6013 6015 6177 6179 6196 6225 6249 6250 6265 6266 6267 6268 6269 6275 6276 6278 6279 6281 6282 6288 6289 6290 6291 6292 6297 6298 6301 6302 6303 6304 6376 6380 6381 6383 6400 6412 6416
- 16n: 7019 7264 7267 7336 7339 7532
- 16p: 8160 8162 10693 10694
- 16u: 12142 12144 12749
- f4d: 16460
- f4f: 17936 17940 17942 17947 17949 17950 17952 18407 18408 18410 18411

Falsi positivi fra le righe trovate (percorsi di file o di ARI, non REST di 7b): 16i 3542, 3626,
3645, 3979 (file dei suoni), 4100 (`queues.conf`); 16l 5740 (`$rec_var/recordings`), 5743 (file
del suono), 6196, 6225, 6249, 6250 (`/recordings/live/…` di ARI); 16n 7019 (file del suono). Il
Task 7 non li tocca.

### Chiamate e conversione

Regole del §25.1 della spec: chiamate alla v1 con la sessione (`v1`/`v1d` dell'intestazione),
diagnostica prima del `check`. «Campi espliciti» vuol dire: il `PATCH` manda tutti i campi del
corpo di oggi più quelli che oggi prendevano il predefinito per assenza (elenco sotto).

| Sezione | Riga | Aiuto | Oggi | v1 |
|---|---|---|---|---|
| 16f | 2978 |  | POST `/{t}/queues` | POST /api/v1/queues JSON, `members` lista |
| 16i | 3581 | aiuto `ca_upload` | POST `/{t}/sounds` | POST /api/v1/sounds JSON + PUT /api/v1/sounds/{name}/file grezzo |
| 16i | 3650 |  | POST `/{t}/queues` | POST /api/v1/queues JSON, `members` lista |
| 16i | 3652 |  | PUT `/{t}/queues/610/settings` | PATCH /api/v1/queues/{number}, campi assenti oggi espliciti |
| 16i | 3655 |  | POST `/{t}/ring-groups` | POST /api/v1/ring-groups JSON |
| 16i | 3658 |  | POST `/{t}/ivrs` | POST /api/v1/ivrs JSON |
| 16i | 3827 |  | POST `/{t}/ring-groups` | POST /api/v1/ring-groups JSON |
| 16i | 3869 |  | POST `/{t}/ring-groups` | POST /api/v1/ring-groups JSON |
| 16i | 3938 | aiuto `ca_live_paused` | GET `/{t}/queues/$1/live` | GET /api/v1/queues/{number}/live |
| 16i | 3942 |  | POST `/{t}/queues` | POST /api/v1/queues JSON, `members` lista |
| 16i | 3975 | aiuto `ca_sound_field` | GET `/{t}/sounds/benvenuto` | GET /api/v1/sounds/{name} (`updated_at` RFC 3339 al posto di `updated_at_ms`) |
| 16i | 3988 |  | PUT `/{t}/sounds/benvenuto` | PATCH /api/v1/sounds/{name} JSON |
| 16i | 4084 |  | GET `/{t}/sounds/avviso` | GET /api/v1/sounds/{name} (`updated_at` RFC 3339 al posto di `updated_at_ms`) |
| 16i | 4091 |  | GET `/{t}/ring-groups/tui` | GET /api/v1/ring-groups/{name} |
| 16j | 4195 | aiuto `sv_live` | GET `/{t}/parking-lots/$1/live` | GET /api/v1/parking-lots/{name}/live |
| 16j | 4199 | aiuto `sv_live_show` | GET `/{t}/parking-lots/$1/live` | GET /api/v1/parking-lots/{name}/live |
| 16j | 4363 |  | POST `/{t}/parking-lots` | POST /api/v1/parking-lots JSON |
| 16j | 4366 |  | POST `/{t}/parking-lots` | POST /api/v1/parking-lots JSON |
| 16j | 4369 |  | POST `/{t}/page-groups` | POST /api/v1/page-groups JSON |
| 16j | 4372 |  | POST `/{t}/page-groups` | POST /api/v1/page-groups JSON |
| 16j | 4732 |  | POST `/{t}/parking-lots` | POST /api/v1/parking-lots JSON (sessione di beta) |
| 16j | 4750 |  | GET `/{t}/parking-lots/auto/live` | GET /api/v1/parking-lots/{name}/live (sessione di beta) |
| 16j | 4793 |  | DELETE `/{t}/parking-lots/auto` | DELETE /api/v1/parking-lots/{name} (204) (sessione di beta) |
| 16k | 4872 | aiuto `vk_box` | GET `/{t}/voicemail-boxes` | GET /api/v1/voicemail-boxes?limit=200 (`items`) |
| 16k | 4878 | aiuto `vk_live` | GET `/{t}/conference-rooms/850/live` | GET /api/v1/conference-rooms/{number}/live |
| 16k | 4891 | aiuto `vk_live_show` | GET `/{t}/conference-rooms/850/live` | GET /api/v1/conference-rooms/{number}/live |
| 16k | 4896 | aiuto `vk_channel` | GET `/{t}/conference-rooms/850/live` | GET /api/v1/conference-rooms/{number}/live |
| 16k | 5090 |  | PUT `/{t}/extensions/130/voicemail` | PATCH /api/v1/extensions/{number}/voicemail, tutti i campi espliciti, `pin` stringa |
| 16k | 5096 |  | PUT `/{t}/extensions/131/voicemail` | PATCH /api/v1/extensions/{number}/voicemail, tutti i campi espliciti, `pin` stringa |
| 16k | 5151 |  | GET `/{t}/voicemail-boxes/130/messages` | GET /api/v1/voicemail-boxes/{number}/messages?limit=200 (`items`, `id`) |
| 16k | 5236 |  | GET `/{t}/voicemail-boxes/130/messages` | GET /api/v1/voicemail-boxes/{number}/messages?limit=200 (`items`, `id`) |
| 16k | 5240 |  | DELETE `/{t}/voicemail-boxes/130/messages/$vk_row` | DELETE /api/v1/voicemail-boxes/{number}/messages/{id} (204) |
| 16k | 5314 |  | PUT `/{t}/extensions/131/voicemail` | PATCH /api/v1/extensions/{number}/voicemail, tutti i campi espliciti, `pin` stringa |
| 16k | 5334 |  | POST `/{t}/ivrs` | POST /api/v1/ivrs JSON |
| 16k | 5337 |  | POST `/{t}/ring-groups` | POST /api/v1/ring-groups JSON |
| 16k | 5416 | aiuto `vk_rows` | GET `/{t}/voicemail-boxes/131/messages` | GET /api/v1/voicemail-boxes/{number}/messages?limit=200 (`items`, `id`) |
| 16k | 5424 |  | DELETE `/{t}/voicemail-boxes/131/messages/$vk_r1` | DELETE /api/v1/voicemail-boxes/{number}/messages/{id} (204) |
| 16k | 5426 |  | PUT `/{t}/voicemail-boxes/131/messages/$vk_r0/folder` | PATCH /api/v1/voicemail-boxes/{number}/messages/{id} `{"folder":"old"}` |
| 16k | 5471 |  | POST `/{t}/conference-rooms` | POST /api/v1/conference-rooms JSON |
| 16k | 5550 |  | POST `/{t}/conference-rooms/850/participants/$ch_134/mute` | POST /api/v1/conference-rooms/{number}/… (204, oggi 200) |
| 16k | 5553 |  | POST `/{t}/conference-rooms/850/participants/$ch_134/unmute` | POST /api/v1/conference-rooms/{number}/… (204, oggi 200) |
| 16k | 5556 |  | POST `/{t}/conference-rooms/850/participants/$ch_134/kick` | POST /api/v1/conference-rooms/{number}/… (204, oggi 200) |
| 16k | 5560 |  | POST `/{t}/conference-rooms/850/lock` | POST /api/v1/conference-rooms/{number}/… (204, oggi 200) |
| 16k | 5569 |  | POST `/{t}/conference-rooms/850/unlock` | POST /api/v1/conference-rooms/{number}/… (204, oggi 200) |
| 16k | 5595 |  | PUT `/{t}/extensions/130/voicemail` | PATCH /api/v1/extensions/{number}/voicemail, tutti i campi espliciti, `pin` stringa (sessione di beta) |
| 16k | 5597 |  | POST `/{t}/conference-rooms` | POST /api/v1/conference-rooms JSON (sessione di beta) |
| 16k | 5610 |  | GET `/{t}/conference-rooms/850/live` | GET /api/v1/conference-rooms/{number}/live (sessione di beta) |
| 16k | 5626 |  | GET `/{t}/voicemail-boxes` | GET /api/v1/voicemail-boxes?limit=200 (`items`) (sessione di beta) |
| 16k | 5645 |  | POST `/{t}/conference-rooms/850/end` | POST /api/v1/conference-rooms/{number}/… (204, oggi 200) |
| 16k | 5689 |  | DELETE `/{t}/conference-rooms/850` | DELETE /api/v1/conference-rooms/{number} (204) (sessione di beta) |
| 16l | 5875 | aiuto `rec_fetch` | GET `/{t}/recordings` | GET /api/v1/recordings?limit=200 (`items`, `next_cursor`, `started_at`) |
| 16l | 5943 |  | POST `/{t}/queues` | POST /api/v1/queues JSON, `members` lista |
| 16l | 5946 |  | PUT `/{t}/queues/$number/settings` | PATCH /api/v1/queues/{number}, campi assenti oggi espliciti |
| 16l | 5952 |  | GET `/{t}/queues/640` | GET /api/v1/queues/{number} |
| 16l | 5953 |  | POST `/{t}/ring-groups` | POST /api/v1/ring-groups JSON |
| 16l | 5988 |  | GET `/{t}/settings/recordings` | GET /api/v1/settings/recordings |
| 16l | 6010 |  | PUT `/{t}/settings/recordings` | PATCH /api/v1/settings/recordings |
| 16l | 6013 |  | PUT `/{t}/settings/recordings` | PATCH /api/v1/settings/recordings |
| 16l | 6177 |  | POST `/{t}/conference-rooms` | POST /api/v1/conference-rooms JSON |
| 16l | 6265 |  | GET `/{t}/recordings` | GET /api/v1/recordings?limit=200 (`items`, `next_cursor`, `started_at`) |
| 16l | 6267 |  | GET `/{t}/recordings/$rec_inbound_id/audio` | resta: rotta del pannello |
| 16l | 6269 |  | GET `/{t}/recordings` | GET /api/v1/recordings?limit=200 (`items`, `next_cursor`, `started_at`) |
| 16l | 6275 |  | GET `/{t}/recordings/$rec_inbound_id/audio` | resta: rotta del pannello |
| 16l | 6278 |  | GET `/{t}/recordings/$rec_inbound_id/download` | resta: rotta del pannello |
| 16l | 6281 |  | GET `/{t}/recordings/$rec_inbound_id/audio` | resta: rotta del pannello |
| 16l | 6288 |  | GET `/{t}/recordings/$rec_inbound_id` | GET /api/v1/recordings/{id} (sessione di beta) |
| 16l | 6290 |  | GET `/{t}/recordings/$rec_inbound_id/audio` | resta: rotta del pannello (sessione di beta) |
| 16l | 6292 |  | GET `/{t}/recordings` | GET /api/v1/recordings?limit=200 (`items`, `next_cursor`, `started_at`) (sessione di beta) |
| 16l | 6297 |  | DELETE `/{t}/recordings/$rec_outbound_id` | DELETE /api/v1/recordings/{id} (204) |
| 16l | 6301 |  | DELETE `/{t}/recordings/$rec_outbound_id` | DELETE /api/v1/recordings/{id} (204) |
| 16l | 6303 |  | GET `/{t}/recordings/$rec_outbound_id` | GET /api/v1/recordings/{id} |
| 16l | 6376 |  | PUT `/{t}/settings/recordings` | GET /api/v1/settings/recordings/retention-preview?retention_days=1 |
| 16l | 6380 |  | GET `/{t}/settings/recordings` | GET /api/v1/settings/recordings |
| 16l | 6381 |  | PUT `/{t}/settings/recordings` | PATCH /api/v1/settings/recordings |
| 16l | 6383 |  | PUT `/{t}/settings/recordings` | PATCH /api/v1/settings/recordings |
| 16l | 6400 | aiuto `rec_expired_gone` | GET `/{t}/recordings/$rec_queue_id` | GET /api/v1/recordings/{id} |
| 16l | 6412 |  | PUT `/{t}/settings/recordings` | PATCH /api/v1/settings/recordings |
| 16l | 6416 |  | DELETE `/{t}/recordings/$id` | DELETE /api/v1/recordings/{id} (204) |
| 16n | 7267 |  | PUT `/{t}/extensions/180/voicemail` | PATCH /api/v1/extensions/{number}/voicemail, tutti i campi espliciti, `pin` stringa |
| 16n | 7336 |  | DELETE `/{t}/sounds/$bk_sound` | DELETE /api/v1/sounds/{name} (204) |
| 16n | 7339 |  | PUT `/{t}/extensions/180/voicemail` | PATCH /api/v1/extensions/{number}/voicemail, tutti i campi espliciti, `pin` stringa |
| 16n | 7532 |  | DELETE `/{t}/sounds/$bk_sound` | DELETE /api/v1/sounds/{name} (204) |
| 16p | 8160 |  | POST `/{t}/parking-lots` | POST /api/v1/parking-lots JSON |
| 16p (seguito) | 10693 |  | DELETE `/{t}/parking-lots/p16p` | DELETE /api/v1/parking-lots/{name} (204) |
| 16u | 12142 |  | POST `/{t}/ring-groups` | POST /api/v1/ring-groups JSON |
| 16u | 12749 |  | DELETE `/{t}/ring-groups/rg16u` | DELETE /api/v1/ring-groups/{name} (204) |
| f4d | 16460 |  | PUT `/{t}/extensions/$f4d_ext2/voicemail` | PATCH /api/v1/extensions/{number}/voicemail, tutti i campi espliciti, `pin` stringa |
| f4f | 17936 |  | PUT `/{t}/extensions/$f4f_ext/voicemail` | PATCH /api/v1/extensions/{number}/voicemail, tutti i campi espliciti, `pin` stringa |
| f4f | 17940 |  | POST `/{t}/ring-groups` | POST /api/v1/ring-groups JSON |
| f4f | 17947 |  | POST `/{t}/queues` | POST /api/v1/queues JSON, `members` lista |
| f4f | 17950 |  | PUT `/{t}/queues/$f4f_qn/settings` | PATCH /api/v1/queues/{number}, campi assenti oggi espliciti |
| f4f | 18407 |  | DELETE `/{t}/queues/$f4f_n` | DELETE /api/v1/queues/{number} (204, oggi 200) |
| f4f | 18410 |  | DELETE `/{t}/ring-groups/f4fgruppo` | DELETE /api/v1/ring-groups/{name} (204) |
| 16i | 3635, 3637 | `ca_upload` | `POST /{t}/sounds` multipart (`benvenuto`, `avviso`) | `POST /api/v1/sounds` JSON + `PUT /api/v1/sounds/{name}/file` grezzo |
| 16k | 5332 | `ca_upload` | `POST /{t}/sounds` multipart (`vksaluto`) | come sopra |
| 16l | 5915 | `ca_upload` | `POST /{t}/sounds` multipart (`recavviso`) | come sopra |
| 16n | 7263 | `ca_upload` | `POST /{t}/sounds` multipart (`$bk_sound`) | come sopra |

Campi delle risposte che cambiano e che le sezioni leggono:

- 16i 4003, 4011-4012: `updated_at_ms` del suono (confronto `-gt`) → `updated_at` RFC 3339: il
  confronto diventa fra stringhe RFC 3339 in UTC dello stesso formato (`[[ "$b" > "$a" ]]`) o
  con una conversione in Python.
- 16k 5237, 5417: messaggi indicati con `folder/index/id` e ordinati per `(folder, index)` →
  messaggi per `id`, elenco in `items` dal più recente; la 5417 ordina da sé per `received_at`
  (e `folder`) per tenere la stessa scelta del messaggio di oggi.
- 16k `vk_box` (4871): elenco nudo → `d["items"]`.
- 16l 5832, 5878, 5892, 6294, 6375, 6407, 6415: `d["recordings"]` → `d["items"]`, `started_ms` →
  `started_at` (RFC 3339: ordinare per la stringa o convertire); `?limit=200`.
- Code: oggi `DELETE` 200, nella v1 204 (f4f 18408 accetta già i due). Comandi di conferenza:
  oggi 200, nella v1 204.
- Conferenze 5471, 5597, 6177: `user_pin`/`admin_pin` `{"set": "…"}` → stringa. Caselle 5090,
  5096, 5314, 5595, 7267, 7339, 16460, 17936: `pin` `{"set": "…"}` → stringa.

Campi da rendere espliciti nei `PATCH` (oggi presi per assenza dal `PUT` che sostituisce):

- **Coda** (`PUT …/settings` → `PATCH /api/v1/queues/{n}`; 3652, 5946, 17950): `moh:
  {"kind":"system"}`, `join_sound: null`, `announce_position: false`, `announce_holdtime: false`,
  `periodic_sound: null`, `max_wait_s: null`, `on_timeout: null`, `max_len: null`, `on_full: null`,
  `on_no_agents: null`, `wrapup_s: 0`, `dynamic_agents: []`, `members: []` quando il corpo di oggi
  non li manda; `record` assente resta anche oggi (nessun cambio).
- **Casella** (`PUT …/voicemail` → `PATCH /api/v1/extensions/{n}/voicemail`): `enabled: false`,
  `email: null`, `attach: true`, `delete_after_email: false`, `language: null`, `max_seconds: 180`,
  `max_messages: 100`, `skip_pin_on_own_phone: false`, `on_no_answer: true`, `on_busy: true`,
  `on_unavailable: true`, `ring_seconds: 20` quando il corpo di oggi non li manda (`BoxInput` e
  `VoicemailBox::new`; il `pin` assente resta anche oggi).
- **Audio** (`PUT /sounds/{name}` form `description`, `phone_code` → `PATCH`): oggi il form
  sostituisce i due campi; il `PATCH` li manda tutti e due (3988).
- Nessun `PUT` di IVR, ring group, paging, lotto o sala nelle sezioni: solo creazioni e
  cancellazioni. Predefiniti del dominio, per i `POST`: IVR `timeout_s` 5, `timeout_repeats` 2,
  `invalid_attempts` 3, `direct_dial` false; ring group `strategy` `all`, `ring_s` 20; paging
  `mode` `one_way`, `skip_busy` true, `auto_answer` `auto`, `max_seconds` 120; lotto `timeout_s`
  120, `on_timeout` `return_to_parker`, `announce_slot` true; sala `max_members` 50,
  `announce_count` true.

### Filtri dell'OpenAPI

- **f4a**, riga 13904 (`f4a_routes=$(f4a_get openapi …)`): esclusione per prefissi
  (`not p.startswith((…))`); i prefissi di 7a `/api/v1/extensions` e `/api/v1/settings` ci sono già
  (coprono `/api/v1/extensions/{number}/voicemail` e `/api/v1/settings/recordings*`). Da
  aggiungere: `/api/v1/sounds`, `/api/v1/ivrs`, `/api/v1/ring-groups`, `/api/v1/page-groups`,
  `/api/v1/parking-lots`, `/api/v1/conference-rooms`, `/api/v1/voicemail-boxes`,
  `/api/v1/recordings`, `/api/v1/queues`. Il testo del `check` (riga 13906, «tolte quelle dei
  pezzi 2 e 7a») diventa «dei pezzi 2, 7a e 7b».
- **f4g**, riga 18604 (`f4g_out=$(f4g_get openapi …)`), `check` alla 18607 contro l'elenco delle
  66 rotte (riga 18472, `# Le 66 rotte v1 della configurazione del tenant`): confronto **esatto**
  con `p.startswith((…, "/api/v1/extensions", …, "/api/v1/settings"))`. Dopo 7b entrerebbero
  `/api/v1/extensions/{number}/voicemail` (GET, PATCH) e `/api/v1/settings/recordings`,
  `/api/v1/settings/recordings/retention-preview` (GET, PATCH, GET): va aggiunto `and not
  (p.endswith("/voicemail") and p.startswith("/api/v1/extensions/") or
  p.startswith("/api/v1/settings/recordings"))`, così le 66 restano confrontate esattamente.

### Demo: `packaging/dev/demo-provision.sh`

**9 chiamate di 7b**, come la spec (7 `seed_one`, 2 `seed_put`). Dopo la conversione `api`,
`seed_one` e `seed_put` (righe 146, 177, 192) non hanno più chiamate e si tolgono.

| Riga | Chiamata di oggi | Forma v1 |
|---|---|---|
| 231 | `seed_one` coda 800 (form, `members=101,102,103`) | `seed_one_v1 … queues 800` con `{"number":"800","display_name":"supporto","strategy":"ring_all","members":["101","102","103"]}` |
| 295 | `seed_one` audio `benvenuto` (multipart con `description`, `phone_code=10`, file) | `GET /api/v1/sounds/benvenuto`; se 404 `POST /api/v1/sounds` `{"name":"benvenuto","description":"Benvenuto del centralino","phone_code":"10"}`; poi `PUT /api/v1/sounds/benvenuto/file` con `Content-Type: audio/wav` e `/root/demo-benvenuto.wav` (anche se la voce è in attesa senza file) |
| 297 | `seed_one` ring group `commerciale` (JSON) | `seed_one_v1 … ring-groups commerciale`, stesso corpo |
| 299 | `seed_put` `/queues/800/settings` (JSON) | `seed_put_v1 … PATCH /queues/800`, stesso corpo più i campi espliciti della coda (sopra) |
| 301 | `seed_one` IVR `menu` (JSON) | `seed_one_v1 … ivrs menu`, stesso corpo |
| 322 | `seed_one` lotto `principale` (JSON) | `seed_one_v1 … parking-lots principale`, stesso corpo |
| 324 | `seed_one` paging `tutti` (JSON) | `seed_one_v1 … page-groups tutti`, stesso corpo |
| 332 | `seed_put` casella di 101 (`{"enabled":true,"pin":{"set":"1234"},"email":…}`) | `seed_put_v1 … PATCH /extensions/101/voicemail` con `pin` stringa e i campi espliciti della casella |
| 334 | `seed_one` sala 850 (`user_pin: {"set":"4321"}`) | `seed_one_v1 … conference-rooms 850` con `"user_pin":"4321"` |

L'ordine conta: la coda 800 (231) prima della rotta in entrata `centralino` che la usa; l'audio
(295) e il ring group (297) prima dell'IVR (301) e del `PATCH` della coda (299, `on_timeout` verso
`commerciale`).

## Step 3: dipendenze delle sezioni

`deps` di `e2e_select` (righe 481-482) oggi: `[16f]=16d [16g]=16f [16l]=16i [16n]=16k`, le altre
16x verso la 16c, le f4 verso la 16c.

| Sezione | Risorse di 7b usate | Chi le crea | In `deps` | Da dichiarare (Task 7) |
|---|---|---|---|---|
| 16f | coda 200 | la 16f (2978) | — | no |
| 16i | audio `benvenuto`/`avviso`, code 610/611, ring group, IVR; `/root/benvenuto.wav` | la 16i (3631-3942) | — | no |
| 16j | lotti `auto`, `rapido`, paging `tutti`, `solo`, lotto di beta | la 16j | — | no |
| 16k | audio `vksaluto` da **`/root/benvenuto.wav`**; IVR `vmmenu`, ring group `vmgruppo`, caselle 130/131, sala 850, sala e casella di beta | la 16k; il file WAV dalla **16i** (3631) | no (16k → 16c) | **`[16k]=16i`** (oppure la 16k genera da sé il WAV, come fa la 16n con `provabackup.wav`) |
| 16l | audio `recavviso` da `/root/benvenuto.wav`; code 640-…, ring group `recgruppo`, sala 860 | la 16l; il file dalla 16i | `[16l]=16i` | no |
| 16n | audio `$bk_sound` (file proprio), casella di 180 (interno proprio), casella di beta della 16k | la 16n; beta dalla 16k | `[16n]=16k` | no (con `[16k]=16i` la catena diventa 16n → 16k → 16i → 16c) |
| 16p | lotto `p16p` | la 16p | `[16p]=16o` | no |
| 16u | ring group `rg16u` | la 16u | `[16u]=16c` | no |
| f4d | casella di `$f4d_ext2` | la f4d | `[f4d]=16c` | no |
| f4f | casella di `$f4f_ext`, ring group `f4fgruppo`, coda `$f4f_qn` | la f4f | `[f4f]=16c` | no |

`ca_upload` è un aiuto della 16i: `skip_section` ne esegue la definizione anche quando la 16i è
saltata, quindi la funzione c'è; manca solo il file WAV.

## Step 4: valori della f4h e comportamenti

### Valori

Grep sull'intero `packaging/test/in-container-test.sh` a `7fc8891`:

| Valore | Occorrenze | Esito |
|---|---|---|
| `182` | 0 | libero |
| `184` | 3, tutte dentro la porta `18443` (righe 670, 997, 1372) | libero come interno |
| `5125`-`5128` | 0 | libere |
| `731`, `732`, `734`-`737` | 0 | liberi |
| `733` | 1, dentro «RFC 4733» (commento, riga 4814) | libero |
| `831`, `862` | 0 | liberi |
| `f4h` (anche `f4hbenvenuto`, `f4hivr`, `f4hrg`, `f4hpage`, `f4hlotto`, `f4hin`, `f4h-app`, `f4h-lettore`) | 0 | liberi |
| DID di `f4hin` | `0612000182` non compare né nello script né in `packaging/` (DID usati: `0612000001`-`0612000180` sparsi, `0612345600`, `0612345678`) | scelto **`0612000182`** |

Nessun valore cambia: spec §26 e Valori del piano restano come sono.

### Ordine degli elenchi di oggi (spec §6)

Dal dominio (`yggdrasil-telephony`), tutti con `sort` di MongoDB (ordine binario delle stringhe,
uguale a quello di `String` in Rust):

| Elenco | Funzione | Ordine | Chiave di `paginate` nella v1 |
|---|---|---|---|
| audio | `sound::list_sounds` | `_id` = `name` | `name` |
| IVR | `ivr::list_ivrs` | `_id` = `name` | `name` |
| ring group | `ring_group::list_ring_groups` | `_id` = `name` | `name` |
| paging | `page_group::list_page_groups` | `_id` = `name` | `name` |
| parcheggio | `parking::list_lots` | `name` | `name` |
| conferenze | `conference::list_rooms` | `_id` = `number` | `number` |
| caselle | `voicemail::list_boxes` | `_id` = `extension` | `extension` |
| code | `queue::list_queues` | `_id` = `number` | `number` |
| messaggi | `services::voicemail::messages` (`spool::list`) | prima `inbox` poi `old`, ciascuna per indice `msgNNNN` | **cambia** (spec §13): dal più recente; chiave crescente consigliata `format!("{:020}\u{0}{}", i64::MAX - received_ms, id)` |
| registrazioni | `recording::recordings_page` | `started_at` decrescente, poi `_id` crescente, pagine da 50 a numero | **cambia** (spec §14): cursore nel dominio sulla stessa coppia (`started_at` decrescente, `_id` crescente): `search_after` deve rispettare questo spareggio |

Tutti gli elenchi per chiave sono già nell'ordine lessicale della chiave di `paginate`: numeri
come stringhe (nessun riempimento: oggi `"1000"` viene prima di `"200"` e così resta nella v1).

### `lock` su una sala vuota (caso 6 della f4h)

`services::conferences::room_command` (`services/conferences.rs:329`): prima `find` (404 se la
sala non è del tenant), poi `state.services.conference_control(…)` che dà **503 `unavailable`**
se l'applicazione ARI non è collegata (`call_services/mod.rs:504`), poi
`ConferenceControl::lock` (`call_services/conference.rs:1374`): sala mai aperta (nessuno stato in
memoria) o chiusa → `ServiceError::NotFound`. Con Asterisk e ARI su, come nella f4h, `POST
…/lock` su una sala senza nessuno è **404 `not_found`**. Lo stesso per `end` (nessun canale →
404).

### Testi di libreria negli errori di oggi (da sostituire nella v1)

| Dove | Oggi | Nella v1 |
|---|---|---|
| `yggdrasil-telephony/src/sound_convert.rs:62` (`unreadable`) | `file audio non leggibile ({DecodeError di symphonia}): sono ammessi …` → 422 su `file` (`services/sounds.rs:152`) | testo nostro senza l'errore della libreria («file audio non leggibile: sono ammessi WAV PCM 8/16/24 bit e MP3»), dettaglio nel log |
| `sound_convert.rs:209` (ricampionamento) | `ricampionamento non riuscito: {errore di rubato}` → 422 su `file` | testo nostro, dettaglio nel log |
| `call_services/conference.rs:173` (`unavailable(AriError)`) | `error.without_url().to_string()` → 503 per mute, unmute, kick, end | testo nostro («Asterisk non raggiungibile»), dettaglio nel log |

Già puliti: AstDB delle code (`services/queue_agents.rs:55-64` e `rejected`, testo «Asterisk non
raggiungibile», dettaglio in `warn!`), ARI non collegata (`call_services/mod.rs:504`, testo
nostro), errori di MongoDB (`ServiceError::internal`, 500 «Errore interno.»). Gli altri testi
di `sound_convert` sono nostri. Il Task 2 sostituisce il testo dell'audio solo nella v1 (il
pannello e la REST di oggi non cambiano finché esistono); il Task 3 quello di ARI.

## Contratti (Step 5-8)

Tutti nel commit di questo task; i Task 2-5 non toccano `api_v1/mod.rs`, `api_v1/extract.rs`,
`services/config_audit.rs`, `audio_file.rs`, `tests/it/main.rs`, `tests/it/common/`, né i tipi di
`yggdrasil-telephony` elencati sotto.

- `api_v1/mod.rs`: `pub mod sounds, ivrs, ring_groups, paging, parking, conferences, voicemail,
  recordings, queues`; `all_routes()` e `openapi()` li uniscono in quest'ordine dopo `settings`.
  Ogni modulo contiene solo `ROUTES = &[]` e un `Doc` vuoto (forma di 7a: righe in `ROUTES`,
  percorsi e schemi in `#[openapi(paths(…), components(schemas(…)))]`, permessi con `declare!`).
- `services::config_audit::ConfigAction`: 36 varianti nuove in fondo (`ALL: [_; 80]`):
  `SoundCreate`, `SoundUpdate`, `SoundUpload`, `SoundDelete`, `IvrCreate`, `IvrUpdate`,
  `IvrDelete`, `RingGroupCreate`, `RingGroupUpdate`, `RingGroupDelete`, `PageGroupCreate`,
  `PageGroupUpdate`, `PageGroupDelete`, `ParkingLotCreate`, `ParkingLotUpdate`,
  `ParkingLotDelete`, `ConferenceRoomCreate`, `ConferenceRoomUpdate`, `ConferenceRoomDelete`,
  `ConferenceRoomLock`, `ConferenceRoomUnlock`, `ConferenceRoomEnd`, `ConferenceRoomMute`,
  `ConferenceRoomUnmute`, `ConferenceRoomKick`, `VoicemailBoxUpdate`, `VoicemailMessageMove`,
  `VoicemailMessageDelete`, `QueueCreate`, `QueueUpdate`, `QueueDelete`, `QueueAgentLogin`,
  `QueueAgentLogout`, `QueueAgentPause`, `QueueAgentResume`, `SettingsRecordings`; nomi del §19.2
  (`sound.create`, …, `queue.agent_resume`, `settings.recordings`), provati da
  `config_audit::tests::action_names` con le stringhe scritte a mano.
- `api_v1/extract.rs`: `BODY_FIELDS` + 60 nomi (`phone_code`, `file`, `origin`, `greeting`,
  `options`, `timeout_s`, `timeout_repeats`, `no_input`, `invalid_sound`, `invalid_attempts`,
  `invalid`, `direct_dial`, `members`, `ring_s`, `cid_prefix`, `skip_busy`, `auto_answer`,
  `max_seconds`, `allowed_classes`, `first_slot`, `slot_count`, `on_timeout`, `fallback`,
  `music_class`, `announce_slot`, `user_pin`, `admin_pin`, `max_members`, `wait_for_admin`,
  `end_on_admin_leave`, `muted_on_join`, `announce_count`, `join_leave_sound`,
  `trunk_reachable`, `record`, `record_announce_sound`, `attach`, `delete_after_email`,
  `max_messages`, `skip_pin_on_own_phone`, `on_no_answer`, `on_busy`, `on_unavailable`, `folder`,
  `retention_days`, `moh`, `join_sound`, `announce_every_s`, `announce_position`,
  `announce_holdtime`, `periodic_sound`, `max_wait_s`, `max_len`, `on_full`, `on_no_agents`,
  `agent_ring_s`, `retry_s`, `wrapup_s`, `dynamic_agents`, `member`); gli altri della lista del
  piano c'erano già (`name`, `description`, `number`, `external_class`, `strategy`, `no_answer`,
  `confirm_external`, `mode`, `enabled`, `pin`, `email`, `language`, `ring_seconds`,
  `announce_sound`, `display_name`, `extension`, `from`, `to`). `QUERY_FIELDS` + `origin`,
  `member`, `enabled`, `folder`, `extension`, `retention_days` (`q`, `from`, `to`, `number` c'erano).
- `crate::audio_file` (nuovo, `pub mod` in `lib.rs`): `pub enum ByteRange { Full, Part { start,
  end }, Unsatisfiable }`, `pub fn parse_range(value: Option<&HeaderValue>, len: u64) ->
  ByteRange` e `pub async fn wav_response(file: tokio::fs::File, len: u64, range:
  Option<&HeaderValue>, attachment: Option<&str>) -> Result<Response, ServiceError>` (200 intero,
  206 con `Content-Range`, 416 senza corpo con `Content-Range: bytes */len`; sempre `audio/wav`,
  `Accept-Ranges: bytes`, `Cache-Control: no-store`, `Content-Length`; `Content-Disposition:
  attachment; filename="…"` con `attachment`). Codice spostato da `recordings/rest.rs`, che ora lo
  usa (`AudioUse::Download` → `Some(filename)`), comportamento invariato; test unitari spostati
  (`byte_ranges_follow_the_http_forms`) più `wav_response_serves_whole_part_or_416`. L'errore è
  `ServiceError`: la v1 lo converte con `?` in `ApiError`.
- `ToSchema` dietro la feature `openapi` (`yggdrasil-telephony`): `RingStrategy`, `RingMember`
  (`ring_group.rs`); `PageMode`, `AutoAnswer` (`page_group.rs`); `ParkTimeout`, `ParkState`
  (`parking.rs`); `Role`, `ConferenceRoomView` (`conference.rs`); `QueueStrategy`,
  `MusicOnHold` (`queue.rs`); `SoundOrigin` (`sound.rs`); `VoicemailFallbacks`
  (`extension.rs`); `VoicemailBoxView` (`voicemail.rs`, trovato dalla ricognizione: campo
  `mailbox` di `BoxStatus`); `RecordingOrigin` (`recording.rs`). `Language` è `SystemLanguage`
  (derivata in 7a); `Destination`, `Greeting`, `RecordOption` c'erano già. Derive diretta nel
  server: `voicemail::spool::{Folder, Greetings}`. Nessun tipo d'archivio con `_id` (`PageGroup`,
  `ParkingLot`, `Sound`, `Ivr`, `RingGroup`, `Queue`, `RecordingMeta`) ha la derive. Nessuno
  schema nuovo nel documento finché un `Doc` non lo usa (i test `api_v1_` sono invariati e verdi).
- Tipi del server senza `ToSchema` (ognuno nel file di un solo task, che fa il suo tipo v1):
  `SoundInfo`, `IvrInfo`, `IvrInput`, `RingGroupInfo`, `RingGroupInput`, `PageGroupInput`,
  `ParkingLotInput`, `ParkingLive`/`LiveSlot`, `RoomInput`, `ConferenceLive`/`LiveParticipant`,
  `BoxInput`, `BoxStatus`, `BoxSummary`, `MessageRow`, `RecordingView`, `QueueSettings`,
  `QueueInfo`, `QueueLive`/`AgentLive`.
- Test: `tests/it/api_v1_sounds_apps.rs` (Task 2), `api_v1_parking_conferences.rs` (Task 3),
  `api_v1_voicemail_recordings.rs` (Task 4), `api_v1_queues.rs` (Task 5), solo con il commento del
  modulo, registrati in `tests/it/main.rs`. Fixture comune `crate::config_v1` di 7a, invariata.
  Il Task 6 registra il suo `api_v1_call_apps_inventory`.

## Scostamenti dalla spec

1. **Dipendenza mancante** `[16k]=16i` (§25.2): la 16k carica `/root/benvenuto.wav` della 16i.
   La spec non la elenca; il Task 7 la dichiara (o fa generare il file alla 16k).
2. **`VoicemailBoxView` del dominio** con `ToSchema`** oltre all'elenco del §21: è il campo
   `mailbox` di `BoxStatus`; il Task 4 può usarlo o fare il suo tipo v1 (la spec chiede una
   `VoicemailBoxView` v1 piatta).
3. **Nome del modulo comune**: `crate::audio_file` con `wav_response` (scelta lasciata al
   costruttore, §28). La risposta dei messaggi vocali (corpo intero con il suo `Content-Type`,
   senza `Range`) non passa da lì: oggi sta in `voicemail/rest.rs` e non usa intervalli.
4. **Spareggio delle registrazioni**: oggi `started_at` decrescente e `_id` **crescente**; la spec
   dice «chiave `started_at` in ms e `_id`» senza verso. Il Task 4 tiene lo spareggio di oggi.
5. Nessun valore della f4h cambia; nessun conteggio della spec è diverso (righe, asserzioni, demo).
