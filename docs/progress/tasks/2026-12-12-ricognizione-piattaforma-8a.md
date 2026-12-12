# Ricognizione della piattaforma e del provisioning, parte a (Fase 4, pezzo 8a, Task 1)

Data: 2026-12-12. Spec: `docs/superpowers/specs/2026-12-12-phase4-platform-a-design.md` (§7, §19,
§21-§22, §24-§27). Piano: `docs/superpowers/plans/2026-12-12-phase4-platform-a.md`, Task 1. Base:
`fd51c83`; i numeri di riga sono quelli di `fd51c83` (in `phones_api.rs` un test e un `use` in più
dopo il Task 1).

Metodo: tipi e servizi con codebase-memory e lettura dei sorgenti; letterali, test e script con
grep e con script usa-e-getta (non committati) che contano per funzione di test, per sezione e per
chiamata.

## Esito in breve

| Voce | Esito |
|---|---|
| Test Rust (Step 1) | i 5 file del §25 confermati, asserzioni uguali alla spec (349, 233, 129, 48, 33); **nessun altro file** monta `provisioning::rest` o `tftp::rest` (solo `app.rs:51` nei sorgenti); `directory_http` chiama una rotta di 8a in **un solo test** (`settings_rest_permissions_and_audit`) più il dettaglio del telefono in due |
| `PermissionDeclaration` residue (Step 1) | dopo 8a restano **67** dichiarazioni con `/{tenant}/…` (94 oggi meno le 27 di `provisioning/rest.rs`): 57 pagine `/{tenant}/admin/…`, 9 di `panel_files.rs` (con la loro `PanelRoute`), 1 `GET /{tenant}/` (`ui.tenant_dashboard`, `ui_auth.rs:2504`, Ruling 3) |
| End-to-end (Step 2) | le righe grezze tornano alla spec (221: 16o 45 con la «fine», 16p 23 con il «seguito», 16q 56, 16r 16, 16s 46, 16v 35); **126** chiamate dirette e **120** punti di chiamata degli aiuti; 17 aiuti da convertire; filtro della f4a a riga **13961** |
| Dipendenze (Step 3) | **nessuna dichiarazione mancante** in `deps` di `e2e_select`: `[16p]=16o`, `[16q]=16p`, `[16r]=16o`, `[16s]=16o`, `[16v]=16c` bastano (dettaglio sotto) |
| Valori f4i (Step 4) | 155, 160, i quattro MAC e `f4i` liberi; versione del firmware **`96.86.0.150`**, porta del TFTP **6971**, rete fidata **`$SIPP_PHONE_IP/32`** |
| Comportamenti (Step 4) | ordini fissati; testo del 409: **«Il telefono 80:5e:c0:aa:16:01 è già nell'inventario»**; **nessun servizio di 8a rigenera Asterisk** (zero notifiche di reload); i tipi della spec §7 sono tutti senza `_id`, con date RFC 3339 e senza segreti |
| Scostamenti dalla spec | quattro, in fondo (il più importante: il 409 «MAC in un altro tenant» non esiste, f4i caso 3) |

## Step 1: test Rust

### Linea di base delle asserzioni

`grep -c assert crates/yggdrasil-server/tests/it/<file>.rs` a `fd51c83`. Dopo la conversione
(Task 5) il conteggio di ogni file, più quello delle asserzioni spostate nei file `api_v1_*`
nuovi, non può scendere.

| File | Asserzioni | Funzioni `#[test]` | Righe | Conversione |
|---|---|---|---|---|
| `phones_api.rs` | 349 | 36 | 2713 | v1 (telefoni, tasti, modelli, impostazioni, token, sconosciuti, file, firmware del tenant, provisioning di piattaforma) |
| `directory_http.rs` | 233 | 25 | 1894 | v1 per `settings_rest_permissions_and_audit`; il resto prepara con `directory_on` (MongoDB) e richiede `/_prov/…`: invariato |
| `firmware_api.rs` | 129 | 12 | 1060 | v1 (libreria, predefiniti, scelte); caricamento e controllo (`upload_request`, `check`) sulla rotta del pannello o v1 secondo il Task 5 |
| `tftp_api.rs` | 48 | 5 | 363 | v1 (`/api/v1/platform/tftp`, `PATCH`) |
| `ui_firmware.rs` | 33 | 2 | 507 | rotta del pannello (§17): solo l'aiuto `upload` (`/platform/firmware?{query}`) e le pagine `/platform/admin/firmware` |

### Test e aiuti che chiamano rotte di 8a, con la sostituta

Elenco per funzione (`test` o `aiuto`), con le rotte come letterali o con `format!` (`{MAC_HEX}`,
`{short_id}`, `{model}` sono segnaposto). Le asserzioni sono quelle della funzione. Mappatura
delle rotte: `/acme/phones` → `/api/v1/phones`; `/acme/phones/models` → `/api/v1/phone-models`;
`/acme/phone-templates…`, `/acme/phone-files…`, `/acme/firmware…`, `/acme/provisioning…` → stessi
nomi sotto `/api/v1`; `/platform/provisioning` e `/platform/tftp` → `/api/v1/platform/…`;
`/platform/firmware/defaults/…` → `/api/v1/platform/firmware-defaults/…`; `PUT` che sostituiscono
→ `PATCH` dove il §7 della spec lo dice (telefono, impostazioni, directory, piattaforma, TFTP,
voce della libreria). Le righe con una dichiarazione (`GET /{tenant}/…`) elencano
`PermissionDeclaration`: sono gli inventari del paragrafo dopo.

### `phones_api.rs`

| Test o aiuto | Righe `assert` | Rotte di 8a | Sostituta |
|---|---|---|---|
| test `crud_and_codes` (r.301) | 15 | `/acme/phones`, `/acme/phones/001122334455`, `/acme/provisioning`, `/acme/phones/80-5E-C0-AA-16-01` | `/api/v1/phones`, `/api/v1/phones/{mac}`, `/api/v1/provisioning`, `/api/v1/phones/80-5E-C0-AA-16-01` |
| test `mac_is_immutable_on_put` (r.390) | 7 | `/acme/phones`, `/acme/phones/{MAC_HEX}`, `/acme/phones/001122334455` | `/api/v1/phones`, `/api/v1/phones/{mac}`, `/api/v1/phones/{mac}` |
| test `detail_has_warnings` (r.465) | 9 | `/acme/phones`, `/acme/phones/{MAC_HEX}` | `/api/v1/phones`, `/api/v1/phones/{mac}` |
| test `preview_masks_password_and_token` (r.542) | 7 | `/acme/phones`, `/acme/provisioning`, `/acme/phones/{MAC_HEX}/preview` | `/api/v1/phones`, `/api/v1/provisioning`, `/api/v1/phones/{mac}/preview` |
| test `settings_url_only_with_scrittura` (r.577) | 19 | `/acme/provisioning` | `/api/v1/provisioning` |
| test `provisioning_view_has_tftp_url_and_dhcp` (r.668) | 11 | `/acme/provisioning` | `/api/v1/provisioning` |
| test `reader_sees_masked_token` (r.722) | 5 | `/acme/provisioning` | `/api/v1/provisioning` |
| test `tftp_url_null_when_off` (r.746) | 5 | `/acme/provisioning` | `/api/v1/provisioning` |
| test `rotation_endpoint_with_and_without_immediate` (r.775) | 8 | `/acme/provisioning`, `/acme/provisioning/token` | `/api/v1/provisioning`, `/api/v1/provisioning/token` |
| test `rotation_updates_the_index_at_once` (r.809) | 3 | `/acme/phones`, `/acme/provisioning/token` | `/api/v1/phones`, `/api/v1/provisioning/token` |
| test `unknown_list_and_delete` (r.840) | 9 | `/acme/provisioning/unknown`, `/acme/provisioning/unknown/805ec0aa1699`, `/acme/phones`, `/acme/phones/models`, `/acme/phones/805ec0aa1601/keys`, `/acme/phone-templates`, `/acme/phone-templates/yealink/T54W`, `/acme/phones/805ec0aa1601`, `/acme/phones/805ec0aa1601/preview`, `/acme/provisioning`, `/acme/provisioning/token`, `/acme/provisioning/unknown/805ec0aa1601`, `/acme/phone-files` | `/api/v1/provisioning/unknown`, `/api/v1/provisioning/unknown/{mac}`, `/api/v1/phones`, `/api/v1/phone-models`, `/api/v1/phones/{mac}/keys`, `/api/v1/phone-templates`, `/api/v1/phone-templates/yealink/T54W`, `/api/v1/phones/{mac}`, `/api/v1/phones/{mac}/preview`, `/api/v1/provisioning`, `/api/v1/provisioning/token`, `/api/v1/provisioning/unknown/{mac}`, `/api/v1/phone-files` |
| test `permissions` (r.927) | 4 | `/acme/phones`, `/acme/phones/models`, `/acme/phone-files`, `/acme/firmware`, `/acme/phone-files/yealink/T54W`, `/acme/phone-files/yealink/T54W/preview`, `/acme/firmware/yealink/T54W` | `/api/v1/phones`, `/api/v1/phone-models`, `/api/v1/phone-files`, `/api/v1/firmware`, `/api/v1/phone-files/yealink/T54W`, `/api/v1/phone-files/yealink/T54W/preview`, `/api/v1/firmware/yealink/T54W` |
| test `audit_entries_never_contain_tokens_or_passwords` (r.993) | 9 | `/acme/phones`, `/acme/phones/{MAC_HEX}`, `/acme/provisioning`, `/acme/provisioning/token`, `/acme/provisioning/unknown/805ec0aa1699` | `/api/v1/phones`, `/api/v1/phones/{mac}`, `/api/v1/provisioning`, `/api/v1/provisioning/token`, `/api/v1/provisioning/unknown/{mac}` |
| test `platform_settings_validation_and_audit` (r.1099) | 14 | `/platform/provisioning` | `/api/v1/platform/provisioning` |
| test `every_phone_route_declares_its_permission` (r.1167) | 2 | `GET /{tenant}/phones` (dichiarazione), `GET /{tenant}/phones/models` (dichiarazione), `GET /{tenant}/phones/{mac}/keys` (dichiarazione), `PUT /{tenant}/phones/{mac}/keys` (dichiarazione), `GET /{tenant}/phone-templates` (dichiarazione), `GET /{tenant}/phone-templates/{vendor}/{model}` (dichiarazione), `PUT /{tenant}/phone-templates/{vendor}/{model}` (dichiarazione), `DELETE /{tenant}/phone-templates/{vendor}/{model}` (dichiarazione), `POST /{tenant}/phones` (dichiarazione), `GET /{tenant}/phones/{mac}` (dichiarazione), `PUT /{tenant}/phones/{m` (dichiarazione) | — |
| test `models_endpoint_lists_the_catalog` (r.1249) | 9 | `/acme/phones/models` | `/api/v1/phone-models` |
| test `create_with_extra_lines_and_codes` (r.1278) | 12 | `/acme/phones`, `/acme/phones/{W70B_HEX}/keys` | `/api/v1/phones`, `/api/v1/phones/{mac}/keys` |
| test `put_without_new_fields_keeps_them` (r.1343) | 18 | `/acme/phones`, `/acme/phones/{MAC_HEX}`, `/acme/provisioning` | `/api/v1/phones`, `/api/v1/phones/{mac}`, `/api/v1/provisioning` |
| test `keys_inherit_custom_and_validation_errors_by_position` (r.1438) | 21 | `/acme/phones`, `/acme/phones/{MAC_HEX}/keys`, `/acme/phone-templates/yealink/T54W`, `/acme/phones/805ec0aa1699/keys` | `/api/v1/phones`, `/api/v1/phones/{mac}/keys`, `/api/v1/phone-templates/yealink/T54W`, `/api/v1/phones/{mac}/keys` |
| test `templates_crud_permissions_and_dect_refused` (r.1553) | 16 | `/acme/phones`, `/acme/phone-templates/yealink/T54W`, `/acme/phone-templates`, `/acme/phone-templates/yealink/W70B`, `/acme/phone-templates/yealink/NOPE`, `/acme/phone-templates/acme/T54W`, `/acme/phones/{MAC_HEX}` | `/api/v1/phones`, `/api/v1/phone-templates/yealink/T54W`, `/api/v1/phone-templates`, `/api/v1/phone-templates/yealink/W70B`, `/api/v1/phone-templates/yealink/NOPE`, `/api/v1/phone-templates/acme/T54W`, `/api/v1/phones/{mac}` |
| test `detail_shows_effective_settings_source_and_new_warnings` (r.1657) | 14 | `/acme/phones`, `/acme/phones/{MAC_HEX}` | `/api/v1/phones`, `/api/v1/phones/{mac}` |
| test `audit_has_keys_and_template_actions_without_secrets` (r.1730) | 7 | `/acme/phones`, `/acme/phones/{MAC_HEX}/keys`, `/acme/phone-templates/yealink/T54W` | `/api/v1/phones`, `/api/v1/phones/{mac}/keys`, `/api/v1/phone-templates/yealink/T54W` |
| test `reader_reads_keys_but_cannot_write_them` (r.1798) | 3 | `/acme/phones`, `/acme/phones/{MAC_HEX}/keys`, `/acme/phones/models` | `/api/v1/phones`, `/api/v1/phones/{mac}/keys`, `/api/v1/phone-models` |
| aiuto `t54w` (r.1911) | 1 | `/acme/phones`, `/acme/phone-files/yealink/T54W` | `/api/v1/phones`, `/api/v1/phone-files/yealink/T54W` |
| test `file_templates_crud_and_validation_errors_with_line` (r.1926) | 28 | `/acme/phone-files`, `/acme/phone-files/yealink/T99X` | `/api/v1/phone-files`, `/api/v1/phone-files/yealink/T99X` |
| test `save_warns_for_real_phones_that_fail` (r.2031) | 4 | (aiuti: nessun URI diretto) | — |
| test `preview_never_shows_passwords` (r.2063) | 13 | `/acme/phones/{MAC_HEX}/preview`, `/acme/phone-files/yealink/T46U/preview` | `/api/v1/phones/{mac}/preview`, `/api/v1/phone-files/yealink/T46U/preview` |
| test `delete_restores_the_generated_file` (r.2169) | 4 | (aiuti: nessun URI diretto) | — |
| test `phone_preview_applies_template_only_for_scrittura` (r.2196) | 7 | `/acme/phones/{MAC_HEX}/preview` | `/api/v1/phones/{mac}/preview` |
| test `firmware_choices_and_effective_view` (r.2227) | 18 | `/acme/firmware`, `/acme/firmware/yealink/T54W`, `/acme/firmware/fanvil/X4U`, `/acme/firmware/yealink/T99X` | `/api/v1/firmware`, `/api/v1/firmware/yealink/T54W`, `/api/v1/firmware/fanvil/X4U`, `/api/v1/firmware/yealink/T99X` |
| test `provisioning_put_keeps_firmware_choices` (r.2308) | 3 | `/acme/provisioning` | `/api/v1/provisioning` |
| test `detail_shows_firmware_status_and_new_warnings` (r.2331) | 11 | `/acme/phones/{MAC_HEX}` | `/api/v1/phones/{mac}` |
| test `audit_has_file_and_firmware_actions_without_source` (r.2407) | 6 | `/acme/firmware/yealink/T54W` | `/api/v1/firmware/yealink/T54W` |
| test `tls_transport_needs_platform_tls` (r.2490) | 10 | `/acme/phones`, `/acme/phones/{MAC_HEX}` | `/api/v1/phones`, `/api/v1/phones/{mac}` |
| test `detail_shows_effective_lines` (r.2564) | 6 | `/acme/phones`, `/acme/phones/{MAC_HEX}` | `/api/v1/phones`, `/api/v1/phones/{mac}` |
| test `detail_warns_when_cert_does_not_cover_host` (r.2636) | 5 | `/acme/phones`, `/acme/phones/{MAC_HEX}` | `/api/v1/phones`, `/api/v1/phones/{mac}` |
| test `permissions_unchanged` (r.2684) | 5 | `/acme/phones`, `/acme/phones/{MAC_HEX}` | `/api/v1/phones`, `/api/v1/phones/{mac}` |

### `directory_http.rs`

| Test o aiuto | Righe `assert` | Rotte di 8a | Sostituta |
|---|---|---|---|
| test `directory_follows_decide_steps` (r.582) | 14 | (aiuti: nessun URI diretto) | — |
| test `no_directory_without_mac` (r.652) | 4 | (aiuti: nessun URI diretto) | — |
| test `wrong_vendor_is_404_without_event` (r.677) | 5 | (aiuti: nessun URI diretto) | — |
| test `unknown_mac_is_noted` (r.703) | 5 | (aiuti: nessun URI diretto) | — |
| test `negative_answers_are_indistinguishable` (r.718) | 3 | (aiuti: nessun URI diretto) | — |
| test `directory_off_and_list_off_are_404` (r.738) | 11 | (aiuti: nessun URI diretto) | — |
| test `serves_each_format_with_headers` (r.773) | 15 | (aiuti: nessun URI diretto) | — |
| test `etag_and_304` (r.880) | 11 | (aiuti: nessun URI diretto) | — |
| test `personal_empty_over_plain_http` (r.939) | 14 | (aiuti: nessun URI diretto) | — |
| test `secure_phone_directory_refused_over_http` (r.973) | 8 | (aiuti: nessun URI diretto) | — |
| test `hot_desk_phone_never_gets_personal` (r.1021) | 6 | (aiuti: nessun URI diretto) | — |
| test `other_phone_never_gets_my_contacts` (r.1053) | 7 | (aiuti: nessun URI diretto) | — |
| test `consent_toggle_does_not_change_config` (r.1086) | 8 | (aiuti: nessun URI diretto) | — |
| test `query_limits` (r.1124) | 12 | (aiuti: nessun URI diretto) | — |
| test `build_semaphore_503` (r.1194) | 6 | (aiuti: nessun URI diretto) | — |
| test `per_phone_bucket_429` (r.1226) | 6 | (aiuti: nessun URI diretto) | — |
| test `twenty_thousand_contacts_under_300_ms` (r.1286) | 9 | (aiuti: nessun URI diretto) | — |
| test `logs_carry_no_query_names_or_token` (r.1354) | 2 | (aiuti: nessun URI diretto) | — |
| test `phone_detail_has_no_personal_fields` (r.1398) | 15 | `/acme/phones/{YEALINK}`, `/acme/phones`, `/acme/phones/{FANVIL}` | `/api/v1/phones/{mac}`, `/api/v1/phones`, `/api/v1/phones/{mac}` |
| test `rubrica_tagliata_and_mai_scaricata_warnings` (r.1489) | 6 | `/acme/phones/{YEALINK}`, `/acme/phones/{SNOM}`, `/acme/phones/{mac}` | `/api/v1/phones/{mac}`, `/api/v1/phones/{mac}`, `/api/v1/phones/{mac}` |
| test `settings_rest_permissions_and_audit` (r.1583) | 24 | `/acme/provisioning/directory` | `/api/v1/provisioning/directory` |
| test `me_reports_phone_directory_last_only_for_self` (r.1731) | 11 | (aiuti: nessun URI diretto) | — |
| test `me_settings_absent_field_is_kept` (r.1790) | 4 | (aiuti: nessun URI diretto) | — |
| test `tenant_isolation_of_directory` (r.1829) | 8 | (aiuti: nessun URI diretto) | — |
| test `template_validation_sees_directory_variables` (r.1853) | 2 | `/acme/phone-files/yealink/T54W` | `/api/v1/phone-files/yealink/T54W` |

### `firmware_api.rs`

| Test o aiuto | Righe `assert` | Rotte di 8a | Sostituta |
|---|---|---|---|
| aiuto `upload_request` (r.223) | 0 | `/platform/firmware?{query}` | `/api/v1/platform/firmware?{query}` |
| test `upload_streams_and_hashes` (r.334) | 19 | `/platform/firmware` | `/api/v1/platform/firmware` |
| test `upload_limits_and_cleanup` (r.369) | 33 | (aiuti: nessun URI diretto) | — |
| aiuto `check` (r.575) | 0 | `/platform/firmware/check?{query}` | `/api/v1/platform/firmware/check?{query}` |
| test `upload_check_answers_like_the_upload_without_a_body` (r.590) | 17 | (aiuti: nessun URI diretto) | — |
| test `bad_params_are_422_before_the_body` (r.642) | 5 | (aiuti: nessun URI diretto) | — |
| test `partial_files_are_removed_at_startup` (r.706) | 1 | (aiuti: nessun URI diretto) | — |
| test `delete_in_use_is_refused` (r.737) | 12 | `/platform/firmware/defaults/yealink/T54W`, `/platform/firmware/{short_id}` | `/api/v1/platform/firmware-defaults/yealink/T54W`, `/api/v1/platform/firmware/{id}` |
| test `update_models_in_use_is_refused` (r.803) | 8 | `/platform/firmware/{}`, `/platform/firmware/defaults/yealink/T57W`, `/platform/firmware/0123456789abcdef` | `/api/v1/platform/firmware/{}`, `/api/v1/platform/firmware-defaults/yealink/T57W`, `/api/v1/platform/firmware/0123456789abcdef` |
| test `defaults_require_library_version` (r.870) | 12 | `/platform/firmware/defaults/{model}`, `/platform/firmware/defaults` | `/api/v1/platform/firmware-defaults/{model}`, `/api/v1/platform/firmware-defaults` |
| test `library_shows_missing_files_and_usage` (r.948) | 6 | `/platform/firmware/defaults/yealink/T54W`, `/platform/firmware` | `/api/v1/platform/firmware-defaults/yealink/T54W`, `/api/v1/platform/firmware` |
| test `platform_audit_has_firmware_actions` (r.976) | 9 | `/platform/firmware/{short_id}`, `/platform/firmware/defaults/yealink/T54W` | `/api/v1/platform/firmware/{id}`, `/api/v1/platform/firmware-defaults/yealink/T54W` |
| test `tenant_session_cannot_reach_platform_firmware` (r.1028) | 5 | `/platform/firmware` | `/api/v1/platform/firmware` |
| test `every_platform_route_requires_admin` (r.1042) | 1 | `/platform/firmware`, `/platform/firmware?vendor=yealink`, `/platform/firmware/check?vendor=yealink&size=1`, `/platform/firmware/0123456789abcdef`, `/platform/firmware/defaults`, `/platform/firmware/defaults/yealink/T54W` | `/api/v1/platform/firmware`, `/api/v1/platform/firmware?vendor=yealink`, `/api/v1/platform/firmware/check?vendor=yealink&size=1`, `/api/v1/platform/firmware/0123456789abcdef`, `/api/v1/platform/firmware-defaults`, `/api/v1/platform/firmware-defaults/yealink/T54W` |

### `tftp_api.rs`

| Test o aiuto | Righe `assert` | Rotte di 8a | Sostituta |
|---|---|---|---|
| test `tftp_set_validates_port` (r.185) | 6 | `/platform/tftp` | `/api/v1/platform/tftp` |
| test `tftp_set_is_audited_and_notifies_listener` (r.224) | 22 | `/platform/tftp` | `/api/v1/platform/tftp` |
| test `tftp_get_shows_listener_status` (r.284) | 14 | `/platform/tftp` | `/api/v1/platform/tftp` |
| test `tenant_session_cannot_reach_platform_tftp` (r.337) | 4 | `/platform/tftp` | `/api/v1/platform/tftp` |
| test `every_platform_route_requires_admin` (r.353) | 2 | `/platform/tftp` | `/api/v1/platform/tftp` |

### `ui_firmware.rs`

| Test o aiuto | Righe `assert` | Rotte di 8a | Sostituta |
|---|---|---|---|
| aiuto `upload` (r.259) | 0 | `/platform/firmware?{query}` | `/platform/firmware?{query} (pannello)` |
| test `page_is_only_for_the_platform_admin` (r.286) | 6 | `/platform/firmware\`, `/platform/admin/firmware\` | `/platform/firmware\ (pannello)`, `/platform/admin/firmware\` |
| test `library_defaults_and_delete_in_use` (r.331) | 27 | `/platform/admin/firmware?esito=predefinito_salvato`, `/platform/admin/firmware?esito=firmware_aggiornato`, `/platform/admin/firmware?esito=firmware_eliminato` | `/platform/admin/firmware?esito=predefinito_salvato`, `/platform/admin/firmware?esito=firmware_aggiornato`, `/platform/admin/firmware?esito=firmware_eliminato` |

### URI costruiti con `format!`

| File | URI |
|---|---|
| `phones_api.rs` | `/acme/phones/{MAC_HEX}`, `/acme/phones/{MAC_HEX}/preview`, `/acme/phones/{MAC_HEX}/keys`, `/acme/phones/{W70B_HEX}/keys`; `/_prov/{token}/{file}` (pubblico, resta) |
| `directory_http.rs` | `/acme/phones/{YEALINK}`, `/acme/phones/{SNOM}`, `/acme/phones/{FANVIL}`, `/acme/phones/{mac}`; `/_prov/…/dir/…` (pubblico, resta) |
| `firmware_api.rs` | `/platform/firmware?{query}`, `/platform/firmware/check?{query}`, `/platform/firmware/{short_id}`, `/platform/firmware/{}` (con lo `short_id` della voce), `/platform/firmware/defaults/{model}` |
| `ui_firmware.rs` | `/platform/firmware?{query}` (resta, rotta del pannello) |
| `tftp_api.rs` | nessuno (letterali) |

### Test che elencano `PermissionDeclaration` o `PanelRoute`

| Test | File | Cosa fa | Destino |
|---|---|---|---|
| `every_phone_route_declares_its_permission` | `phones_api.rs` | le 27 dichiarazioni di `provisioning/rest.rs` con operazione e livello | Task 5: sulle dichiarazioni v1 (`/api/v1/…`) |
| `every_panel_route_exists_and_refuses_bearer` | `api_v1_inventory.rs` | impara le `PanelRoute` del tenant | Task 5: impara anche le due `/platform/…` (§17) |
| `every_v1_route_declares_permission`, `events_routes_are_self_routes` | `api_v1_inventory.rs` | dichiarazioni v1 | senza modifiche (nessun conflitto) |
| `all_routes_contains_v1_routes` | `api_v1_inventory.rs` | elenca a mano i `ROUTES` dei moduli di 7a e 7b | **Task 5**: aggiungere i quattro moduli di 8a all'elenco `modules` (il Task 1 non tocca questo file); oggi passa perché il confronto è solo «contiene» |
| `tenant_entries_have_a_matching_permission_declaration` | `ui_routes_declared.rs` | ogni voce del pannello ha una dichiarazione | invariato |
| `no_old_declarations`, `no_old_tenant_config_declarations` | `api_v1_config_inventory.rs`, `api_v1_call_apps_inventory.rs` | assenza delle dichiarazioni vecchie di 7a e 7b | invariati |
| `every_*_declares_its_permission` | `call_routes.rs`, `classes.rs`, `schedules.rs`, `hotdesk.rs`, `routing_rules.rs`, `call_apps_api.rs`, `call_services_api.rs`, `conferences_api.rs`, `voicemail_api.rs` | test di pezzi precedenti, filtrati per le loro rotte | invariati |

### `PermissionDeclaration` con `/{tenant}/…` che restano dopo 8a (`no_old_tenant_declarations`)

Oggi 94; tolte le 27 di `provisioning/rest.rs` restano **67**, e `no_old_tenant_declarations` deve
ammetterne esattamente questi insiemi (Ruling 3):

| Insieme | Quante | Dove | Criterio nel test |
|---|---|---|---|
| Rotte interne del pannello (`PanelRoute`) | 9 dichiarazioni (`contacts.export`, `contacts.import`, `cdr.export`, `sounds.file`, `sounds.upload`, `recordings.listen`, `recordings.download`, `voicemail_boxes.messages.listen`, `voicemail_boxes.messages.download`), più le loro `PanelRoute` (con le due `/me/contacts…`) | `panel_files.rs` righe 65-165 | il percorso è in una `PanelRoute` |
| Pagine del pannello `/{tenant}/admin/…` | 57 | `ui_auth.rs` (29), `ui_call_apps.rs` 9, `ui_call_services.rs` 6, `ui_voicemail.rs` 5, `ui_contacts.rs` 3, `ui_applications.rs` 2, `ui_users.rs` 2, `ui_recordings.rs` 1 | il percorso comincia per `/{tenant}/admin/` |
| Cruscotto del tenant | 1: `GET /{tenant}/` (`ui.tenant_dashboard`) | `ui_auth.rs:2504` | `operation` che inizia per `ui.` |

`GET /{tenant}/password` e `POST /{tenant}/logout` non sono `PermissionDeclaration` (stanno in
`PASSWORD_CHANGE_ROUTES`). Nessun'altra dichiarazione `/{tenant}/…` esiste (`security/rest.rs`,
`backup/rest.rs`, `sip_tls/rest.rs` non ne hanno).

## Step 2: end-to-end

Script: `packaging/test/in-container-test.sh` (20103 righe). Intervalli delle sezioni a `fd51c83`:
16o 7603-8132, 16p 8133-8517, 16q 8518-9164, 16r 9165-10058, 16s 10059-10734, «16p (seguito)»
10735-10769, «16o (fine)» 10770-10807, 16v 12825-13778. Nessun aiuto dell'intestazione (righe
1-7602) usa percorsi di 8a: tutti sono definiti dentro le sezioni.

### Righe grezze, chiamate e `check`

«Righe grezze» = righe con un percorso di 8a, commenti e testi dei `check` compresi, senza le
pagine `/admin/…` (come la spec); «chiamate dirette» = richieste con `api`, `api_json`,
`pv_phone`, `kp_keys` o `curl` verso una rotta di 8a, senza le pagine; «punti di chiamata» = usi
degli aiuti di 8a (`pv_platform`, `pv_url`, `kp_phone`, `kp_keys`, `fq_*`, `ts_put`, `ts_phone`,
`ts_upload`, `ts_sv` per `ts_stato`, `dv_put`, `dv_detail`); `check` = righe che cominciano con
`check` (un ciclo conta una volta), con le righe di 8b comprese: è la linea di base da non far
scendere.

| Sezione | Righe grezze (spec) | Chiamate dirette | Punti di chiamata | `check` (linea di base) | Note |
|---|---|---|---|---|---|
| 16o | 41 (+4 nella «fine» = 45) | 25 (+2 nella «fine») | 7 (+1 nella «fine») | 155 (+8 nella «fine») | 6 pagine `/admin/phones…` restano |
| 16p | 19 (+4 nel «seguito» = 23) | 13 (+2 nel «seguito») | 14 | 104 (+11 nel «seguito») | 5 pagine restano |
| 16q | 56 (57 con `fq_dir=/var/lib/yggdrasil/firmware`, falso positivo) | 34 | 34 | 178 | 9 pagine restano |
| 16r | 16 | 11 | 4 | 284 | 22 righe di 8b restano com'erano; 2 pagine |
| 16s | 46 | 21 | 25 | 183 | 4 pagine; 13 righe di 8b restano; `ts_rest17` usa `/platform/security/check` (8b): resta |
| 16v | 35 | 18 | 35 | 331 | 4 pagine; 8 righe di 8b restano |
| Totale | 221 | 126 | 120 | 1235 (+ 27 nelle code) | |

Le righe di 8b escluse (spec §26.1): 16o 6, 16q 2, 16r 22, 16s 13, 16v 8: confermate nel codice
(`/platform/security/…`, `/platform/backup/…`, `/platform/sip-tls…`).

### Aiuti da convertire (17)

| Aiuto | Riga | Oggi | v1 |
|---|---|---|---|
| `pv_platform` | 7664 | `PUT /platform/provisioning` | `PATCH /api/v1/platform/provisioning` con i campi che il corpo manda (tre campi espliciti se la sezione contava sul vecchio azzeramento) |
| `pv_url` | 7669 | `GET /$2/provisioning` | `GET /api/v1/provisioning` (con `v1_tenant_header` o il cookie del tenant) |
| `pv_phone` | 7683 | REST dei telefoni di acme (`PUT`/`POST`/`DELETE`) | `POST /api/v1/phones`, `PATCH /api/v1/phones/{mac}` (senza `mac`), `DELETE` |
| `kp_keys` | 8199 | `PUT /$tenant_slug/phones/$2/keys` | `PUT /api/v1/phones/$2/keys` |
| `kp_phone` | 8225 | `POST /$tenant_slug/phones` | `POST /api/v1/phones` |
| `fq_upload` | 8564 | `POST /platform/firmware?…` | `POST /api/v1/platform/firmware?…` |
| `fq_check` | 8570 | `POST /platform/firmware/check?…&size=` | `POST /api/v1/platform/firmware/check?…&size=` |
| `fq_put_template` | 8578 | `PUT /$tenant_slug/phone-files/$2` | `PUT /api/v1/phone-files/$2` |
| `fq_choice` | 8582 | `PUT /$2/firmware/$4` | `PUT /api/v1/firmware/$4` (tenant col suo cookie) |
| `fq_default` | 8586 | `PUT /platform/firmware/defaults/$2` | `PUT /api/v1/platform/firmware-defaults/$2` |
| `ts_stato` | 10161 | `GET /platform/tftp` | `GET /api/v1/platform/tftp` |
| `ts_put` | 10170 | `PUT /platform/tftp` | `PATCH /api/v1/platform/tftp` |
| `ts_phone` | 10235 | `GET /$tenant_slug/phones/$2` | `GET /api/v1/phones/$2` |
| `ts_upload` | 10261 | `POST /platform/firmware?…` | `POST /api/v1/platform/firmware?…` |
| `dv_put` | 12964 | `PUT /$tenant_slug/provisioning/directory` (`dv_settings` manda **tutti** i campi) | `PATCH /api/v1/provisioning/directory`: `dv_settings` già manda tutti i campi, quindi stesso corpo |
| `dv_detail` | 12970 | `GET /$tenant_slug/phones/$2` | `GET /api/v1/phones/$2` |
| `dv_networks` | 12978 | `PUT /$tenant_slug/provisioning` con le altre impostazioni lette da `GET` | `PATCH /api/v1/provisioning` con le sole `networks` |

`pv_events` (`/platform/security/events`) e `ts_rest17` (`/platform/security/check`) sono di 8b: restano. Le funzioni
sono tutte a inizio riga dentro le sezioni, quindi `skip_section` le definisce anche con la
sezione saltata (le conversioni devono mantenerle così).

### Conversione secondo il §26.2: punti che la ricognizione ha trovato

- Le chiamate `PUT /$tenant_slug/phones/<mac>` della 16p (`kp-v-pieno`, `kp-override`,
  `kp-parziale`) e della 16r/16q mandano `vendor`, `model`, `extension` (e `label`/`transport`):
  nel `PATCH` si tolgono solo i campi che non cambiano, senza `mac`; `kp-parziale` («senza
  `extra_lines`») è già un `PATCH` senza quei campi.
- `pv-reti`/`ts-reti-*`/`tr-reti`: i `PUT /provisioning` mandano `sip_host:null`,
  `resync_min:60`, `language:"it"`, `networks:[…]`: nel `PATCH` bastano `networks` (e
  `sip_host:null` dove lo azzerano di proposito).
- `PUT /platform/provisioning` (`pv_platform`): i corpi della 16o spengono (`public_url:null`,
  `sip_host:null`) o accendono: `PATCH` con tutti e tre i campi (`allow_plain_http` incluso)
  perché il vecchio `PUT` metteva `allow_plain_http:false` se assente.
- Le 422 con `{"errors": […]}` (tasti e file) diventano `d["error"]["rows"]`; i 409 del firmware
  usato `{"in_use_by": […]}` diventano `d["error"]["users"]`; il 409 «versione già presente»
  del §16 della spec è **422 su `version`** (Ruling 4 del ledger): le asserzioni a 409 della 16q
  per il controllo preventivo con la stessa versione restano 422 (`grep -c "c'è già"`).
- I caricamenti della 16q (`fq_upload`, 3 `curl` con `Expect: 100-continue` o `--limit-rate`) e
  della 16s (`ts_upload`) provano il comportamento del servizio, non la pagina: **passano tutti
  alla v1**. La pagina dei firmware (rotta del pannello `POST /platform/firmware`) si prova con
  la f4i (caso 9) e con `panel_firmware_routes_stay`; nella 16q restano sul pannello solo le
  `GET /…/admin/…` (9 righe). Lo scostamento dal §26.1 è questo: nessun caricamento della 16q
  «prova la pagina».

### Filtro della f4a

Riga **13961** (`f4a_routes=…`): `not p.startswith((…))` con i prefissi dei pezzi 2, 7a e 7b. Da
aggiungere in fondo (Task 6), come stringhe dell'elenco: `"/api/v1/phones"`,
`"/api/v1/phone-models"`, `"/api/v1/phone-templates"`, `"/api/v1/phone-files"`,
`"/api/v1/provisioning"`, `"/api/v1/firmware"`, `"/api/v1/platform/provisioning"`,
`"/api/v1/platform/tftp"`, `"/api/v1/platform/firmware"` (quest'ultimo copre anche
`firmware-storage` e `firmware-defaults`). La riga 13966 (`check` «20 di §10.2 e §10.3»)
non cambia.

## Step 3: dipendenze delle sezioni

Analisi: per ogni sezione, le variabili usate e assegnate solo in un'altra sezione
(assegnazioni non letterali non sopravvivono a `skip_section`) e le funzioni.

| Sezione | Risorse di 8a che usa e non crea | Sezione che le crea | In `deps`? | Dichiarare nel Task 6 |
|---|---|---|---|---|
| 16o | nessuna (crea telefoni 1601-1609, impostazioni, utenti `pv_reader`, `pv_no_phones`) | — | `16c` (regola `16[d-o]`) | niente |
| 16p | `pv_reader_cookie`, `pv_no_phones_cookie`, `pv_*` (variabili non letterali), provisioning di piattaforma acceso | 16o | `[16p]=16o` | niente |
| 16q | telefoni 805ec0aa1609 e 000b82aa1611 con `kp_ua_*`, `pv_reader_cookie`, `pv_tok_*`, `pv_url_beta`, `pv_new_pass_190`, `pv_pass_191` | 16p (telefoni, `kp_xml`), 16o (`pv_*`) | `[16q]=16p` (che porta 16o) | niente |
| 16r | `pv_platform_on`, `pv_platform_plain`; funzioni `pv_phone`, `pv_platform`, `pv_url` | 16o | `[16r]=16o` | niente |
| 16s | `pv_platform_on`, `pv_reader_cookie`; funzioni `pv_*` | 16o | `[16s]=16o` | niente |
| 16v | solo **funzioni** e letterali: `pv_platform`, `pv_url` (16o), `ts_put` e `ts_port` (16s), `fq_put_template` (16q), `pv_https`, `pv_plain`; prepara da sé telefoni, template e provisioning | 16o, 16s, 16q (definizioni) | `[16v]=16c` | niente: `skip_section` definisce funzioni e letterali delle sezioni saltate. **Vincolo**: nella conversione `pv_platform`, `pv_url`, `ts_put`, `fq_put_template` devono restare funzioni a inizio riga (le usa la 16v anche con 16o, 16q e 16s saltate) |
| «16p (seguito)» | `kp_ua_t54w` (letterale) | 16p | gira con la 16p | niente |
| «16o (fine)» | `pv_dir`, `pv_https`, `pv_health_saved`, `pv_ui_base_saved` (letterali) | 16o | gira con la 16o | niente |

Le altre variabili esterne trovate (`ca_tenant_login` 16i, `tui_bin` 16e, `bk_dir` e `bk_keys` 16n,
`platform_login` 16e, `tls_dir`, `ui_base`) sono letterali e non dipendono da 8a. Una sola
nota per il Task 6: se una sezione convertita usa gli aiuti `v1`/`v1d` con `$v1_tenant_header`,
quest'ultimo è un letterale (riga 2034, vuoto) e resta definito; l'unico punto in cui vale `beta`
è la 16u (righe 12759-12762), fuori da 8a.

## Step 4: valori e comportamenti

### Valori della f4i

| Valore | Esito | Scelta |
|---|---|---|
| interni 155 e 160 | grep di `\b155\b` e `\b160\b` sull'intero script: 0 righe | confermati |
| MAC `805ec0aaf401`, `000b82aaf402`, `805ec0aaf499`, `805ec0aaf403` | 0 righe per `aaf4` | confermati |
| prefisso `f4i` | 0 righe | confermato |
| versione del firmware | usate 96.86.0.70/.71/.80/.98/.99/.100 (16o-16q), 2.12.1, 10.1.99.1, 10.1.175.12 | **`96.86.0.150`** (nessuna riga) |
| porta del TFTP | usate 69, 6969 (`ts_port`), 6970 (16s), 5060, 5061, 5062, 5080 | **6971** (nessuna riga) |
| rete fidata del container dei telefoni | la 16s aggiunge `$SIPP_PHONE_IP/32` come rete **fidata** della piattaforma (`sec_add_network`, `POST /platform/security/networks`, 8b) e `$SIPP_ALT_IP` resta fuori; con `networks: []` del tenant il file si serve | **`$SIPP_PHONE_IP/32` fidata**, aggiunta con `sec_add_network` e tolta con `sec_remove_network` (8b: il vecchio percorso resta fino a 8b); `networks` del tenant a `[]` |

Nessun valore occupato: la spec §27 e il piano non cambiano per i valori.

### Ordine di ogni elenco di oggi (spec §7)

| Elenco | Ordine di oggi | Fonte | Chiave per `paginate` |
|---|---|---|---|
| telefoni | `_id` (MAC a 12 cifre minuscole) crescente | `list_phones` → `sort({_id: 1})` | MAC a 12 cifre |
| catalogo (`phone-models`) | ordine di `MODELS` (dominio) | `phones::models()` | indice nel catalogo (stringa a larghezza fissa) o `vendor/model` secondo il Task 2: l'ordine del catalogo **non** è lessicale su `vendor/model` |
| modelli dei tasti | `_id` crescente (`vendor/model`), poi filtrati sul catalogo | `list_templates` → `sort({_id: 1})` | `vendor/model` |
| sconosciuti | `last_seen` **decrescente** | `list_unknown` → `sort({last_seen: -1})` | non lessicale: il Task 3 deve scegliere una chiave (MAC) e dichiarare l'ordine cambiato, oppure paginare in memoria sull'ordine di oggi con un cursore sull'indice |
| file personalizzati | `_id` crescente, filtrati sul catalogo | `list_file_templates` | `vendor/model` |
| firmware del tenant | ordine di `MODELS` filtrato da `has_firmware` | `phones::firmware` | come il catalogo |
| libreria (`platform/firmware`) | `vendor`, `version`, `_id` (sha256) crescenti | `list_firmware` | `vendor/version/sha256` |
| predefiniti | mappa `"<vendor>/<modello>"` (`BTreeMap`, lessicale) | `FirmwareDefaults` | `vendor/model` |

### Testo del 409 sul MAC già presente

`TelephonyError::Conflict` di `create_phone`: **«Il telefono 80:5e:c0:aa:16:01 è già nell'inventario»**
(il MAC nella forma `display()`, in qualunque forma sia stato scritto; nessun altro testo).
L'interno pieno è `full_message(...)` (già fissato da `phones_api::crud_and_codes`). **Non esiste
un 409 per un MAC in un altro tenant**: l'inventario sta nel database del tenant e lo stesso MAC
in `acme` e `beta` è due telefoni distinti (la 16o crea `80:5E:C0:AA:16:03` in `beta`).
Fissato dal test `phones_api::duplicate_mac_text_is_fixed_and_inventory_is_per_tenant` (tre forme
del MAC, stesso testo; stesso MAC accettato in `beta`, il doppione lì ha lo stesso testo).

### Servizi di 8a che rigenerano Asterisk (spec §21)

**Nessuno.** Né `services::phones`, né `services::firmware`, né `services::tftp` chiamano
`regenerate_and_reload` (l'elenco dei file che la chiamano non li contiene) né toccano
`asterisk_reload`; i telefoni non entrano nella configurazione generata (`config_gen` non legge
`PHONES_COLLECTION`; la usa solo `sip_tls` per i riferimenti). Un `PATCH` del telefono aggiorna
l'indice del provisioning (`refresh_index`/`set_platform`) e non rigenera: il conteggio atteso
con il `ReloadCounter` è **0**, non «al più 1» (i test `patch_one_reload` dei Task 2-4 asseriscono
`settled() == 0`). `tftp_set` riavvia il listener TFTP (un altro meccanismo).

### Come i test di oggi provocano `RenderBusy` e `NoSpace`

- `RenderBusy`: `state.provisioning.renders.clone().acquire_many_owned(yggdrasil_server::provisioning::MAX_RENDERS as u32)`
  e tenere il permesso (`provisioning_http::busy_render_is_503_without_last_error`); poi
  `phone_service::preview(.., true)` dà `ServiceError::RenderBusy`. Con un file personalizzato
  salvato per il modello (`put_file_template`).
- `NoSpace`: `state.provisioning.free_space_override = Some(MIB + 1000)` (lo stato `AppState` è
  mutabile prima di costruire il router) e un caricamento da 60 000 byte (`firmware_api::upload_limits_and_cleanup`,
  `upload_check_answers_like_the_upload_without_a_body`); il messaggio è «Spazio libero
  insufficiente: servono {N} MiB liberi dopo il caricamento, ce ne sono {M}» (nessun percorso).
  Libreria piena (409, campo `size`): `firmware_limits.max_library = 150_000`.
- Il contratto per il Task 4: `fx.state.provisioning.free_space_override` e `firmware_limits`
  si cambiano prima di `fx.router()` (il router clona lo stato).

### Messaggi di oggi che riportano testo di librerie (da sostituire nella v1)

| Dove | Oggi | Nella v1 |
|---|---|---|
| rotazione del token, corpo non JSON o con campi sconosciuti (`provisioning/rest.rs`, `rotate_token`) | `Invalid { field: "immediate", message: "corpo non valido: {errore di serde}" }` | testo nostro su `immediate`, dettaglio nel log (Task 3) |
| lettura del corpo del firmware (`services::firmware::upload`, `UploadError::Io`) | `internal(...)` (log, risposta senza testo) | già senza testo: la v1 dà «Errore interno.»; `Interrupted` ha già un testo nostro («Caricamento interrotto…») |
| rendering del file personalizzato (`TemplateError.message` da minijinja) | testo ripulito da `redact` nel dominio (`custom.rs`) | invariato: le `rows` portano il testo del dominio (spec §13: «messaggi già ripuliti dal servizio»); l'`internal` per `RenderFailure` non ha testo |
| query illeggibile del caricamento (`upload_query`/`firmware_check`) | `Malformed { field: "query", message: "parametri del caricamento non leggibili" }` | nella v1 `V1Query` dà 422 sul campo (nostro testo) |
| `ServiceError::Failed { message }` e `Internal` | log | «Errore interno.» |

### Tipi della spec §7: `_id`, date, segreti

Controllati campo per campo (`services/phones.rs`, `services/firmware.rs`, `services/tftp.rs`):
`PhoneRow`, `PhoneKeysView`, `TemplateRow`, `ModelRow`, `ProvisioningView`, `DirectorySettingsView`,
`UnknownRow`, `FileTemplateRow`, `FileTemplateView`, `FirmwareRow`, `PlatformProvisioning`: **nessun
`_id`**, date solo attraverso `date()` (RFC 3339) o `String`, nessun segreto fuori dalle regole di
oggi (URL e guida mascherati nel servizio con `can_write`; sorgente del file solo se il handler
la lascia passare). Quattro tipi v1 nuovi, come dice la spec: `PhoneView` (piatto), `FirmwareEntryView`
(`id` al posto di `short_id`; `EntryRow` ha `short_id`, `sha256`, `uploaded_at` String RFC 3339),
`FirmwareDefaultView`, `TftpSettingsView`. **Scostamento**: `TftpView` *è* serializzabile (c'è un
`impl Serialize` a mano in `tftp.rs`, con `since` già RFC 3339 tramite `date()`): la spec §7 dice
il contrario; il tipo v1 serve comunque per `ToSchema` (Task 4). `LibraryView` (`entries`,
`total_size`, `quota`) si divide in elenco e `firmware-storage`.

## Contratti prodotti dal Task 1

Nomi e firme esatte (i Task 2-5 li consumano senza toccare i file del Task 1):

- `yggdrasil_server::api_v1::{phones, provisioning, phone_files, platform_provisioning}`: ognuno
  con `pub const ROUTES: &[V1Route] = &[];` e `pub struct Doc;` (`#[derive(OpenApi)]
  #[openapi(paths())]`); `all_routes()` li concatena dopo `queues::ROUTES` nell'ordine `phones`,
  `provisioning`, `phone_files`, `platform_provisioning`; `openapi()` li unisce nello stesso ordine.
  Chi riempie un modulo cambia `ROUTES` e il `#[openapi(paths(…), components(schemas(…)))]` del proprio `Doc`.
- Macro `platform!("GET /api/v1/platform/…")`: **spostata** prima dei moduli (accanto a `declare!`)
  e riscritta con `$crate::api_v1::PlatformRoute`, così il Task 4 la usa nel suo modulo senza
  toccare `mod.rs`. Le righe `platform!` esistenti restano dove sono.
- `api_v1::error`: `ApiError::from(ServiceError::KeyErrors(v))` → 422 `validation`,
  «Alcuni tasti non sono validi.», `rows` = `[{"module", "index", "message"}]`;
  `TemplateErrors(v)` → 422 `validation`, «Il file personalizzato non è valido.», `rows` =
  `[{"line", "message"}]` (`line` `null` se assente); `NoSpace { message }` → 507
  `insufficient_storage` con il messaggio del servizio; `RenderBusy` → 503 `unavailable`,
  «Troppi rendering in corso: riprova fra poco.», `retry_after = Some(5)` (header `Retry-After: 5`).
  `ErrorDetail` documenta `rows` per i tre usi e `insufficient_storage` nell'elenco dei codici.
- `api_v1::extract`: `impl V1Platform { pub fn ctx_for_write(&self, client: Option<&crate::ClientAddr>) -> Result<PlatformCtx, ApiError> }`
  (403 `forbidden` senza `ClientAddr`; `PlatformCtx { admin: PlatformAdminId(admin_id), ip: Some(ip) }`).
  Nel handler: `client: Option<Extension<ClientAddr>>` e `platform.ctx_for_write(client.as_ref().map(|c| &c.0))`.
  `QUERY_FIELDS` in fondo: `vendor`, `model`, `kind`, `outdated`, `version`, `models`, `file_name`,
  `sha256`, `note`, `size` (`extension` c'era). `BODY_FIELDS` in fondo: `mac`, `vendor`, `model`,
  `label`, `extra_lines`, `expansion_modules`, `overrides`, `keys`, `source`, `sip_host`,
  `resync_min`, `networks`, `time_format`, `ringtone`, `immediate`, `extensions`, `shared`,
  `personal`, `max_entries`, `refresh_min`, `outside_prefix`, `type`, `version`, `public_url`,
  `allow_plain_http`, `models`, `note` (quelli già presenti non si ripetono: `extension`,
  `transport`, `mode`, `language`, `timezone`, `enabled`, `port`).
- `yggdrasil_server::firmware_upload` (modulo `pub` in `lib.rs`):
  `pub struct FirmwareUploadQuery { vendor, version, models, file_name, sha256, note: Option<String> }`
  (`Debug, Default, Deserialize, IntoParams`, `parameter_in = Query`);
  `pub struct FirmwareCheckQuery { vendor, version, models, file_name, sha256, note, size: Option<String> }`
  (stessa derive; **campi ripetuti, non `flatten`**: `IntoParams` non lo accetta) con
  `pub fn into_upload(self) -> FirmwareUploadQuery`;
  `pub fn upload_params(query: FirmwareUploadQuery) -> services::firmware::UploadParams`;
  `pub fn check_size(query: &FirmwareCheckQuery) -> Result<u64, ServiceError>` (`Invalid` su `size`);
  `pub fn declared_length(headers: &HeaderMap) -> Option<u64>` (Ruling 12). `provisioning/rest.rs`
  li usa con lo stesso comportamento; la v1 e `panel_files` li riusano.
- `services::phones` (moduli figli privati con `pub use …::*;`): `PhonePatch { vendor: Option<Vendor>, model: Option<String>, extension: Option<Option<String>>, transport: Option<Transport>, label: Option<Option<String>>, extra_lines: Option<Vec<ExtraLine>>, expansion_modules: Option<u8>, overrides: Option<PhoneOverrides> }`;
  `SettingsPatch { sip_host: Option<Option<String>>, resync_min: Option<u32>, language: Option<ProvLanguage>, networks: Option<Vec<String>>, timezone: Option<Option<String>>, time_format: Option<Option<TimeFormat>>, ringtone: Option<Ringtone> }`;
  `DirectorySettingsPatch { enabled, extensions, shared, personal: Option<bool>, max_entries: Option<u32>, refresh_min: Option<u32>, outside_prefix: Option<String> }`;
  `PlatformPatch { public_url: Option<Option<String>>, sip_host: Option<Option<String>>, allow_plain_http: Option<bool> }`.
  Tutte `Debug, Clone, Default, PartialEq, Eq` con `is_empty()`; **solo le strutture** (Ruling 1):
  i Task 2, 3 e 4 aggiungono **solo funzioni** (`patch`, `patch_settings`,
  `patch_directory_settings`, `patch_platform`) nei file `phone_patch.rs`, `settings_patch.rs`,
  `platform_patch.rs` e non toccano `phones.rs`.
- `ToSchema` (feature `openapi`) sui tipi di `yggdrasil-telephony`: `Vendor`, `DeviceKind`,
  `Transport`, `FetchScheme`, `RefusedReason`, `ExtraLine`, `ProvLanguage`, `PlatformProvisioning`,
  `TimeFormat`, `Ringtone`, `PhoneOverrides`, `EffectiveSettings`, `DhcpHint`, `FirmwareChoice`,
  `FirmwareSource`, `FirmwareWarning`, `FirmwareStatus`, `TemplateMode`, `TemplateError`,
  `ServiceCode`, `KeyKind`, `Key`, `KeyError`, `KeyAction`, `ResolvedKey`, `KeyWarning`; e
  diretta (con `#[schema(value_type = Option<String>, format = DateTime)]` sulle date) sui tipi di
  `services/phones.rs`: `PhoneRow`, `PhoneWarning`, `FileTemplateKind`, `FirmwareDetail`,
  `KeysSource`, `ExpansionRow`, `ModelRow`, `KeysMode`, `PhoneKeysView`, `KeysInput`,
  `TemplateRow`, `TemplateView`, `FetchView`, `RefusedView`, `SrtpView`, `LineView`,
  `DirectoryFetchView`, `DirectoryUrlView`, `PhoneDirectoryView`, `ProvisioningView`, `UnknownRow`,
  `FileTemplateRow`, `TemplateFailureView`, `FileTemplateView`, `FileTemplateInput`, `SavedTemplate`,
  `TemplatePreview`, `FirmwareChoiceInput`, `FirmwareRow`, `DirectoryFormatExample`,
  `DirectorySettingsView`, `DirectorySettingsInput`. `PhoneDetail` **non** ha `ToSchema` (lo
  sostituisce `PhoneView`, Task 2). Nessuno schema compare nell'OpenAPI finché un `Doc` non lo
  usa. `PhoneWarning` mescola varianti unitarie rinominate e due `untagged`: compila, ma lo
  schema generato va controllato dal Task 2 quando lo pubblica.
- `tests/it/common/config_v1.rs`: `ConfigFx::platform_cookie(&self) -> String` (cookie firmato
  `ygg_platform_session=…`, amministratore nuovo a ogni chiamata), `ConfigFx::platform_admin(&self)
  -> (String, String)` (id amministratore, cookie), `ConfigFx::router_with_client(&self) -> Router`
  (v1 con lo strato di `ClientAddr` da `x-test-ip`; `router()` resta la variante senza strato),
  `pub(crate) fn with_client_layer(router: Router) -> Router` (stesso strato per qualunque router,
  per esempio `app_router`), `pub(crate) const TEST_IP: &str = "127.0.0.1"` (da mandare in
  `x-test-ip` con `send_raw(..., &[("x-test-ip", TEST_IP)], ...)`); `pub(crate) fn capture_logs()
  -> LogCapture` (sottoscrittore globale con `OnceLock`, una sola installazione per processo,
  `LogCapture::text() -> String`). Provato dal test `config_v1::platform_helpers_work`.
- `tests/it/main.rs` registra `api_v1_phones`, `api_v1_provisioning`, `api_v1_platform_provisioning`,
  `api_v1_provisioning_inventory` (file con la sola riga di documentazione).

## Scostamenti dalla spec

1. **§27 caso 3 (f4i): «con la sessione di beta lo stesso MAC 409» è sbagliato.** L'inventario è
   per tenant: lo stesso MAC in `beta` è 201 (provato da `duplicate_mac_text_is_fixed_and_inventory_is_per_tenant`
   e dalla 16o). Un 409 del doppione c'è solo dentro lo stesso tenant, col testo fissato sopra.
   Il caso 3 va riscritto così: doppione in `acme` → 409 `conflict` con il testo; con beta lo
   stesso MAC (`805ec0aaf401`) → 201, e `GET /api/v1/phones/805ec0aaf401` con la sessione di beta
   mostra il suo, non quello di acme (il caso 11 usa `805ec0aaf403`, il telefono di beta: lì il
   404 di `805ec0aaf401` vale prima che beta lo crei). L'anti-obiettivo §4 («un messaggio che
   nomina un altro tenant») resta rispettato: nessun testo nomina un tenant.
2. **§21 / Valori del piano: «un `PATCH` del telefono ne fa al più una [rigenerazione]»** è zero:
   nessun servizio di 8a rigenera Asterisk. I test d'integrazione asseriscono zero notifiche.
3. **§7: «`TftpView` non è serializzabile»** è inesatto (ha un `Serialize` a mano); il tipo v1
   `TftpSettingsView` serve per `ToSchema` e non cambia il JSON.
4. **§26.1: «i caricamenti della 16q che provano la pagina restano come sono»**: nessun
   caricamento della 16q prova la pagina (provano il servizio); passano tutti alla v1 e la pagina
   si prova con la f4i (caso 9) e con `panel_firmware_routes_stay`. In più, §16/§19 «versione già
   presente 409» è 422 su `version` (Ruling 4 del ledger).
5. **Conteggi**: la 16q ha 56 righe grezze (57 con un falso positivo, `fq_dir=…/firmware`); le
   chiamate vere sono 126 dirette e 120 attraverso gli aiuti, non 221.
