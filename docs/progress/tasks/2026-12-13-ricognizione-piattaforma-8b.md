# Ricognizione della piattaforma, parte b (Fase 4, pezzo 8b, Task 1)

Data: 2026-12-13. Spec: `docs/superpowers/specs/2026-12-13-phase4-platform-b-design.md` (§7-§10,
§13-§14, §17, §21-§25). Piano: `docs/superpowers/plans/2026-12-13-phase4-platform-b.md`, Task 1,
con i Ruling del ledger di pre-flight (R1-R15). Base: `14a84a0`; i numeri di riga sono quelli di
`14a84a0`.

Metodo: tipi e servizi con codebase-memory e lettura dei sorgenti; letterali, test e script con
grep e con script usa-e-getta (non committati) che contano per funzione di test, per sezione e per
punto di chiamata.

## Esito in breve

| Voce | Esito |
|---|---|
| Test Rust (Step 1) | asserzioni uguali alla spec (155, 124, 145, 68); oltre ai quattro file, **nessun altro test** monta `security::rest`, `backup::rest` o `sip_tls::rest`; nei sorgenti solo `app.rs:49-51` |
| Tipi «come sono» (Step 1) | `RuleSettings`, `CheckResult` (+ `CheckLevel`), `SipTlsStatus`, `ActiveCertView`, `LastErrorView`, `TenantTlsUse` vanno bene: nomi inglesi, date RFC 3339 (stringhe), nessun segreto; **nessun tipo v1 nuovo** |
| Archivio illeggibile (Step 1) | pannello e TUI **leggono** il campo `nome` (`invalid_message("nome")` → `UNREADABLE_BACKUP`): il campo `archive` del §17.2 **non si fa** (Ruling 5) |
| End-to-end (Step 2) | righe grezze uguali alla spec (108); **40** chiamate dirette (39 righe) e **145** punti di chiamata degli aiuti nelle undici sezioni; **due sezioni in più** toccate dagli aiuti (16p e f4c); filtro della f4a a riga **13990** |
| Dipendenze (Step 3) | **nessuna dichiarazione mancante** in `deps` di `e2e_select` |
| Valori f4j (Step 4) | `198.51.100.0/24`, `192.0.2.0/24`, `203.0.113.77` e `f4j` liberi (`192.0.2.173` della f4g è un trunk del tenant, cancellato dalla f4g e mai approvato dalla piattaforma) |
| Scostamenti dalla spec | quattro, in fondo |

## Step 1: test Rust

### Linea di base delle asserzioni

`grep -c assert crates/yggdrasil-server/tests/it/<file>.rs` a `14a84a0`. Dopo la conversione
(Task 2 e 3) il conteggio di ogni file non può scendere.

| File | Asserzioni | Conversione |
|---|---|---|
| `security_api.rs` | 155 | v1 (§8), Task 2 |
| `backup_api.rs` | 124 | v1 (§9), Task 3; il download anche sulla rotta del pannello |
| `sip_tls_api.rs` | 145 | v1 (§10), Task 3 |
| `ui_backup.rs` | 68 | rotta del pannello del download (§12), Task 3 |

Il router vecchio è montato a mano dalle fixture: `security_api.rs:102`, `backup_api.rs:192`,
`sip_tls_api.rs:190` (`<dominio>::rest::router(state).layer(...)` con lo strato `x-test-ip`), e da
`ui_backup.rs` per il download. Gli aiuti `call`/`send` di ciascun file prendono il percorso: si
convertono sostituendo il router della fixture con `api_v1::router` (o l'app di
`tests/it/common/config_v1.rs`) e i percorsi.

### `security_api.rs` (155)

| Test | Asserzioni | Rotte di oggi | Sostituta v1 |
|---|---|---|---|
| `security_routes_need_a_platform_session` | 3 | i sei `GET` (costante a riga 189) + `POST networks`, `POST bans`, `PUT access`, `PUT settings`, `DELETE networks/10.0.0.0%2F8` | stesse risorse v1 (`PATCH access`, `GET/PATCH rules`); 401 `unauthenticated` JSON |
| `tenant_session_gets_401` | 1 | i sei `GET` | v1, 401 |
| `add_and_remove_network_are_audited_with_ip` | 12 | `POST/GET networks`, `DELETE networks/203.0.113.0%2F24` | v1; `items` con `implicit` |
| `duplicate_network_is_422` | 4 | `POST networks` ×2 | v1: **409 `duplicate` su `network`** (§8.1, Ruling 3) |
| `implicit_zones_are_listed_read_only_with_reason` | 4 | `GET networks`, `DELETE networks/127.0.0.0%2F8` | v1: implicite in `items` con `reason`; `DELETE` 404 |
| `trusted_only_platform_without_own_network_is_refused_with_the_message` | 11 | `PUT/GET access`, `POST networks` | v1 `PATCH access`; 409 `conflict` col messaggio con l'IP (§17.1) |
| `access_put_without_provisioning_keeps_the_saved_value` | 8 | `PUT/GET access` | v1 `PATCH`: campo assente resta (diventa la prova del §8.2) |
| `adding_a_blocked_network_with_own_ip_is_refused` | 5 | `POST networks` | v1, 409 `conflict` |
| `removing_the_trusted_network_in_use_is_refused` | 4 | `POST networks`, `PUT access`, `DELETE networks/198.51.100.0%2F24` | v1, 409 `conflict` |
| `manual_ban_of_own_ip_is_refused` | 5 | `POST bans` | v1, 409 `conflict` |
| `tui_has_no_lockout_check` | 4 | nessuna (servizio) | invariato |
| `manual_ban_of_trusted_ip_is_refused` | 6 | `POST networks`, `POST bans` | v1: **422 `validation` su `ip`** (oggi campo `ip_trusted`, Ruling 3) |
| `manual_ban_defaults_to_all_scopes_and_is_audited` | 13 | `POST/GET bans` | v1; `scope: "tutti"`, `started_at`/`ends_at` RFC 3339, `created_by` |
| `unban_reopens_http_at_once` | 9 | `POST/GET bans`, `DELETE bans/{id}`, `DELETE bans/non-un-id`, `GET bans?history=true` | v1; id illeggibile 404 |
| `automatic_bans_are_not_audited` | 2 | nessuna (servizio) | invariato |
| `settings_out_of_range_are_422` | 8 | `PUT settings` | v1 `PATCH rules`; 422 sul campo (`<regola>.threshold`, …: Ruling 2) |
| `settings_change_is_audited_without_values_in_subject` | 7 | `POST networks`, `PUT settings` | v1 `PATCH rules` |
| `events_endpoint_has_no_account_ids` | 9 | `GET events` | v1, `items` con `seq` e `at` RFC 3339 |
| `events_have_detail` | 4 | `GET events` | v1 |
| `settings_round_trip_includes_prov_scan` | 6 | `PUT/GET settings` | v1 `PATCH/GET rules` |
| `settings_put_without_prov_scan_keeps_the_saved_rule` | 5 | `PUT/GET settings` | v1 `PATCH rules` (campo assente resta) |
| `check_endpoint_returns_the_list` | 7 | `GET check` | v1, `d["checks"]` |
| `changes_without_client_addr_are_forbidden` | 5 | `POST networks`, `POST bans`, `PUT access` (senza `ClientAddr`) | v1: **403 `forbidden`** JSON (oggi 403 senza corpo) |
| `active_ban_on_own_ip_triggers_the_lockout_check` | 3 | `POST networks` | v1, 409 |
| `networks_and_sip_access_regenerate_the_acl` | 7 | `POST networks`, `PUT access`, `DELETE networks/192.0.2.0%2F24` | v1 |
| `unknown_ban_is_404_and_history_keeps_thirty_days` | 3 | `DELETE bans/{id}`, `GET bans?history=true` | v1 (e `GET bans/{id}` nuova) |

### `backup_api.rs` (124)

| Test | Asserzioni | Rotte di oggi | Sostituta v1 |
|---|---|---|---|
| `status_lists_backups_and_settings` | 16 | `GET /platform/backup` | `GET …/backup` + `…/backup/settings` + `…/backup/files` |
| `settings_validation_returns_422` | 11 | `PUT …/impostazioni`, `GET …/backup` | `PATCH …/backup/settings`, 422 su `time`/`keep` |
| `run_now_returns_202_and_the_file_appears` | 7 | `POST …/esegui`, `GET …/backup` | `POST …/backup/run` → 202, `{name}`, `Location` |
| `run_now_while_busy_is_409` | 6 | `POST …/esegui`, `DELETE …/file/{name}`, `POST …/file/{name}/ripristina` (con `BackupLock`) | v1, 409 `conflict` |
| `download_streams_the_file_and_audits` | 9 | `GET …/file/{name}`, `GET …/file/{missing}` | v1 `…/files/{name}/file` **e** rotta del pannello |
| `bad_names_are_400_and_never_touch_the_disk` | 5 | `all_routes(name)` (riga 323: le sei rotte) | v1: **422 `validation` su `name`** |
| `delete_audits_and_removes_summary` | 9 | `DELETE …/file/{name}`, `GET …/backup` | `DELETE …/files/{name}` → 204 |
| `restore_endpoint_restores_and_audits` | 13 | `POST …/file/{name}/ripristina` (anche con un nome inesistente) | `POST …/files/{name}/restore` → `RestoreView` |
| `restore_of_encrypted_tenant_with_tls_off_warns` | 5 | `…/ripristina` | v1, `warnings` |
| `restore_with_unknown_migrations_is_422_with_the_names` | 3 | `…/ripristina` | v1, 422 su `migrations` |
| `failed_restore_after_start_is_audited_with_the_outcome` | 5 | `…/ripristina` (con `FailPoint::CollectionSwap`) | v1, **500 `operation_failed`** col testo di `failure_message` |
| `restore_audit_is_written_even_if_the_client_goes_away` | 4 | `…/ripristina` (richiesta abbandonata) | v1 |
| `rest_never_returns_the_key` | 5 | `GET /platform/backup/chiave`, `/platform/backup/key` | v1: nessuna rotta della chiave (`…/backup/key` 404 JSON) |
| `reveal_key_and_key_saved_are_audited` | 4 | nessuna (servizio) | invariato |
| `non_platform_user_gets_401_or_403` | 5 | `all_routes` | v1, 401 |
| `disabled_status_builds_no_context_folder_or_key` | 9 | `GET …/backup` | `GET …/backup` (stato) e `…/backup/files` (elenco vuoto 200) |
| `disabled_flag_is_true_only_without_schedule_and_backups` | 3 | nessuna (servizio) | invariato |
| `context_is_built_on_first_use_after_setup` | 5 | `GET …/backup`, `POST …/esegui` | v1 |

### `sip_tls_api.rs` (145)

Gli aiuti `put_enabled` (riga 247), `enable` (305) e `send` passano da `PUT /platform/sip-tls`:
diventano `PATCH` con `{enabled, confirm_restart}`.

| Test | Asserzioni | Rotte di oggi | Sostituta v1 |
|---|---|---|---|
| `enable_without_source_is_422` | 8 | `PUT`, `POST reload`, `GET` | v1: 422 su `enabled` (`PATCH`), senza campo (ricarica) |
| `enable_installs_and_regenerates` | 23 | `PUT` (aiuto `enable`) | v1 |
| `renewal_is_picked_up_by_the_watcher` | 9 | `PUT` (aiuto) | v1 |
| `bad_pairs_never_replace_the_active_one` | 13 | `PUT`, `POST reload`, `GET` | v1, 422 col messaggio della coppia |
| `key_never_leaves_tls_dir` | 4 | `GET`, `POST reload` | v1 |
| `disable_with_references_is_409` | 7 | `PUT` | v1: **409 `in_use`** con `users` e `rows` |
| `disable_removes_transport` | 18 | `PUT` | v1 (`confirm_restart: true`) |
| `manual_reload_is_audited` | 12 | `POST reload` | v1 |
| `tenant_session_cannot_reach_platform_sip_tls` | 3 | `GET`, `POST reload` | v1, 401 |
| `every_platform_route_requires_admin` | 2 | `GET`, `POST reload` | v1, 401 |
| `disable_restart_timeout_is_an_error` | 14 | `PUT` | v1: 503 `unavailable` col testo di oggi |
| `failed_generation_never_leaves_a_false_state` | 16 | `POST reload` (e `PUT` nell'aiuto) | v1: **500 `operation_failed`** |
| `failed_reload_after_renewal_is_retried` | 16 | `POST reload` | v1 |

### `ui_backup.rs` (68)

Solo `download_uses_the_rest_route_with_the_panel_session` (5 asserzioni) chiama una rotta di 8b
(`GET /platform/backup/file/{name}`): passa alla rotta del pannello (§12), stesso percorso. Gli
altri nove test (63 asserzioni) chiamano pagine e server function: invariati.

### Tipi «come sono» (§7), campo per campo

| Tipo | Campi | Esito |
|---|---|---|
| `RuleSettings` (telephony) | `enabled`, `threshold`, `window_min` | inglese, nessuna data, nessun segreto |
| `CheckResult` (server) | `id: u8`, `level: CheckLevel`, `title`, `remedy` | inglese; `CheckLevel` ha i valori del dominio `ok`, `avviso`, `errore` (Ruling 11: anche lui ha `ToSchema`) |
| `SipTlsStatus` (server) | `enabled`, `source`, `active`, `last_error`, `next_check`, `ca_bundle`, `references`, `updated_at`, `updated_by`, `restart_pending` | inglese; date come stringhe RFC 3339 (`rfc3339()` di `services/sip_tls.rs`, `jiff::Timestamp`, UTC); niente PEM né chiave |
| `ActiveCertView` | `fingerprint`, `short`, `source`, `subject`, `issuer`, `sans`, `not_before`, `not_after`, `installed_at`, `days_left` | inglese, RFC 3339; impronta e nomi del certificato pubblico, nessun segreto |
| `LastErrorView` | `at`, `message` | RFC 3339; `message` viene solo da testi fissi (`GENERATION_FAILED`, `RESTART_UNCONFIRMED`, `APPLY_FAILED`, «Installazione del certificato non riuscita») o da `PairError`, i cui testi non hanno percorsi (`io_reason` riduce l'I/O a «non esiste», «permesso negato», «errore di lettura») |
| `TenantTlsUse` (telephony) | `tenant`, `extensions`, `phones`, `trunks` | inglese, conteggi |
| `CertSource` (telephony) | `panel`, `dedicated` | valori minuscoli |

Derive `ToSchema` aggiunti (nessuno schema pubblicato finché un `Doc` non li usa): `Zone`,
`Access`, `BanScope`, `BanRule`, `RuleId`, `RuleSettings`, `CertSource`, `TenantTlsUse` dietro
`#[cfg_attr(feature = "openapi", …)]`; `SipTlsStatus`, `ActiveCertView`, `LastErrorView`,
`CheckResult`, `CheckLevel`, `BackupKind` diretti. Nessun altro tipo annidato.

### Mappatura degli errori di sicurezza (§8.1, §8.3, §8.5)

`SecuritySettings::validate()` (telephony, `security.rs:351`) e i servizi danno:

| Origine | `ServiceError` di oggi | v1 |
|---|---|---|
| `SecurityError::TooManyNetworks` (`add_network`) | `Invalid { field: "network_list_full" }` | 409 `limit_reached` (Ruling 3) |
| `SecurityError::NoteTooLong` | `Invalid { field: "note" }` | 422 `validation` su `note` |
| `SecurityError::DuplicateNetwork(_)` | `Invalid { field: "network_duplicate" }` | 409 `duplicate` su `network` (Ruling 3) |
| CIDR illeggibile nel corpo | (handler) | 422 `validation` su `network` |
| `SecurityError::Threshold(r)` (`r` ∈ `sip_password`, `sip_scan`, `web_login`, `prov_scan`) | `Invalid { field: "settings" }` in `set_settings` | 422 su `<r>.threshold` (Ruling 2, in `patch_settings`) |
| `SecurityError::Window(r)` | idem | 422 su `<r>.window_min` |
| `SecurityError::BanBase` | idem | 422 su `ban_base_s` |
| `SecurityError::BanMax` | idem | 422 su `ban_max_s` |
| `SecurityError::Recidive` | idem | 422 su `repeat_memory_s` |
| `SecurityError::BanBaseAboveMax` | idem | 422 su `ban_base_s` |
| IP del blocco illeggibile | `Invalid { field: "ip" }` | 422 su `ip` |
| durata fuori da 60 s - 30 giorni | `Invalid { field: "duration_s" }` | 422 su `duration_s` |
| IP fidato in un blocco manuale | `Invalid { field: "ip_trusted" }` | 422 `validation` su `ip`, testo nostro (Ruling 3) |
| anti-chiusura | `LockOut { ip }` | 409 `conflict` «Il salvataggio escluderebbe il tuo indirizzo <ip> dal pannello della piattaforma.» (mappatura comune, fatta qui) |
| rete o blocco assente, id illeggibile | `NotFound` | 404 `not_found` |

### Mappatura di `SipTlsServiceError` (§10)

| Variante | Oggi | v1 (`sip_tls_error`, Task 3) |
|---|---|---|
| `NoSource` | 422 testo `NO_SOURCE` | 422 `validation` su `enabled` nel `PATCH`, senza campo nella ricarica |
| `Pair(PairError)` | 422 testo della coppia | 422 `validation`, messaggio della coppia |
| `InUse(Vec<TenantTlsUse>)` | 409 `{"message", "references"}` | 409 `in_use`, `users` = slug, `rows` = `[{tenant, extensions, phones, trunks}]` |
| `RestartRequired` | 409 testo `RESTART_REQUIRED` | `ApiError::restart_required("confirm_restart", RESTART_REQUIRED)` |
| `RestartUnconfirmed` | 503 testo `RESTART_UNCONFIRMED` | 503 `unavailable`, stesso testo |
| `Apply(String)` | 500 testo | `ApiError::operation_failed(testo)` (testi fissi del dominio) |
| `Service(ServiceError)` | mappatura del servizio | `ApiError::from` |

### Archivio illeggibile (§17.2): campo `nome`

`from_restore_error` (`services/backup.rs:138`) dà `Invalid { field: "nome" }` solo per
`RestoreError::Archive(_)`; il nome non valido (`InvalidName`) è `Malformed { field: "nome" }`.
Pannello e TUI **leggono** il campo: `yggdrasil_ui::backup::invalid_message("nome")` →
`UNREADABLE_BACKUP` (`yggdrasil-ui/src/backup.rs:311`), usato da `ui_backup.rs:49` e
`tui_channel/backup.rs:29`. Quindi il cambio `nome` → `archive` del §17.2 non si fa (Ruling 5): la
v1 distingue `Invalid { "nome" }` (archivio illeggibile, 422 su `name` col testo fisso) da
`Malformed { "nome" }` (nome non valido, 422 su `name` col testo di oggi). `services/backup.rs` non
cambia.

## Step 2: end-to-end

Righe con percorsi di 8b (fuori da `/api/v1`), per sezione: **16m 30, 16n 15, 16o 6, 16q 2, 16r 22,
16s 13, 16t 4, 16u 4, 16v 8, f4b 2, f4i 2** = 108, come la spec. Nessuna riga di 8b in altre
sezioni; ma gli aiuti con percorsi di 8b sono chiamati anche dalla **16p** e dalla **f4c** (sotto).

### Aiuti con percorsi di 8b (29)

Trovati come funzioni il cui corpo ha un percorso di 8b o chiama un altro di questi aiuti
(chiusura). `sec_get`, `sec_send`, `bk_send` prendono il percorso come argomento: si convertono le
chiamate, non l'aiuto. Un aiuto convertito converte tutte le sezioni che lo usano: si convertono
dove sono definiti, nella sezione indicata.

| Aiuto | Definito | Chiama | Conversione |
|---|---|---|---|
| `sec_get`, `sec_send` | 16m `6539`, `6544` | `api`/`api_json` col percorso dato | invariati; i chiamanti passano il percorso v1 (scritture con `v1`/`v1d` se serve il corpo d'errore) |
| `sec_ban_id`, `sec_ban_field`, `sec_not_banned` | 16m `6553`, `6561`, `6566` | `GET …/bans` | `GET /api/v1/platform/security/bans?limit=200`, `d["items"]` |
| `sec_banned` | 16m `6557` | `sec_ban_id` | segue |
| `sec_unban` | 16m `6571` | `sec_ban_id` + `DELETE …/bans/$id` | v1 |
| `sec_events`, `sec_events_at_least` | 16m `6578`, `6582` | `GET …/events` | `…/events?limit=200`, `d["items"]` |
| `sec_ip_events_since` | 16m `6949` | `GET …/events` e **`e['at'] >= <epoch>`** | `at` è RFC 3339: confronto con `datetime.fromisoformat(...).timestamp()` in `json_get` (o `date -d`) |
| `sec_add_network`, `sec_remove_network` | 16m `6588`, `6591` | `POST …/networks`, `DELETE …/networks/<cidr %2F>` | v1, stessi codici (201, 204) |
| `bk_get`, `bk_state`, `bk_state_is` | 16n `7089`, `7093`, `7098` | `GET /platform/backup` | stato da `GET /api/v1/platform/backup`; **le espressioni Python dei chiamanti cambiano** (`d['ultimo_esito']…` → `d['last_run']…`, `d['file']` → elenco da `…/backup/files`) |
| `bk_names`, `bk_has_kind` | 16n `7222`, `7225` | `bk_state` su `d['file']`, `f['nome']`, `f['tipo']` | `GET …/backup/files?limit=200`, `items`, `name`, `kind` |
| `bk_send` | 16n `7103` | col percorso dato | invariato; chiamanti con i percorsi v1 |
| `pv_events` | 16o `7688` | `GET …/events` | `…/events?limit=200`, `d["items"]` |
| `tr_status`, `tr_sv` | 16r `9306`, `9310` | `GET /platform/sip-tls` | `GET /api/v1/platform/sip-tls` (stessi campi) |
| `tr_reload` | 16r `9320` | `POST …/sip-tls/reload` | v1 |
| `tr_disable_restart` | 16r `9972` (dentro la sezione) | `curl PUT …/sip-tls {"enabled":false,"restart":true}` | `PATCH /api/v1/platform/sip-tls {"enabled":false,"confirm_restart":true}` |
| `ts_rest17`, `ts_rest17_is` | 16s `10266`, `10270` | `GET …/check`, `d` come lista | `d["checks"]` |
| `ts_scan`, `ts_scan_is` | 16s `10249`, `10252` | `sec_events` | segue |
| `ts_tls_off` | 16s `10274` | `curl PUT …/sip-tls` | come `tr_disable_restart` |
| `dv_events`, `dv_scan_more` | 16v `13016`, `13431` | `pv_events` | segue |
| `f4c_api_event_after` | f4c `15629` | `sec_events` + `d` come lista degli eventi | `d["items"]` (la f4c va riprovata: non è nell'elenco della spec) |
| `f4i_restore` | f4i `19752` | `sec_remove_network` | segue |

### Chiamate di 8b per sezione

Chiamate dirette = righe (fuori dagli aiuti e dai commenti) con un percorso di 8b in una chiamata
`api`, `api_json`, `curl`, `sec_get`, `sec_send` o `bk_send`; punti di chiamata = invocazioni degli
aiuti della tabella sopra. `check` = righe `check` nel blocco della sezione (linea di base del
Task 6; per 16o, 16p e 16t sommano i blocchi «fine»/«seguito»).

| Sezione | Righe grezze | Chiamate dirette | Punti di chiamata degli aiuti | `check` |
|---|---|---|---|---|
| 16m | 30 | 10 (riga 6992 ne ha due) | 37 | 134 |
| 16n | 15 | 6 | 9 | 131 |
| 16o | 6 | 2 | 12 | 163 |
| 16p | 0 | 0 | 2 (`pv_events`) | 115 |
| 16q | 2 | 1 | 4 | 178 |
| 16r | 22 | 8 | 33 | 284 |
| 16s | 13 | 4 | 15 | 183 |
| 16t | 4 | 2 | 1 | 254 |
| 16u | 4 | 2 | 1 | 248 |
| 16v | 8 | 3 | 17 | 331 |
| f4b | 2 | 1 | 9 | 152 |
| f4c | 0 | 0 | 2 (`f4c_api_event_after`, `sec_events`) | 104 |
| f4i | 2 | 0 | 7 | 123 |

Le righe grezze contano anche i testi dei `check` e i commenti; le chiamate sono meno delle righe
dove un `check` ripete il percorso nel testo, di più dove un aiuto è chiamato molte volte (16m,
16r).

Chiamate dirette (righe): 16m 6654, 6658, 6662, 6789, 6854, 6864, 6877, 6892, 6992, 7005; 16n
7305, 7343, 7413, 7448, 7461, 7569; 16o 7970, 7978; 16q 9056; 16r 9492, 9497, 9678, 9859, 9862,
9916, 9945, 9965; 16s 10295, 10645, 10688, 10725; 16t 11859, 11884; 16u 12705, 12735; 16v 13492,
13705, 13717; f4b 15079.

Conversioni particolari (§24.2):
- `PUT …/access` (16m 6854, 6864; 16o 7970, 7978) mandano già i tre campi `sip`, `web_tenant`,
  `web_piattaforma` (e la 16o `provisioning`): `PATCH` con gli stessi campi, `web_piattaforma` →
  `web_platform`.
- `PUT …/settings` (16m 6877, 6892) usa i file `/root/sec-impostazioni-60.json` e
  `…-iniziali.json` scritti dalla 16m col formato di oggi (`recidive_s`): vanno riscritti con
  `repeat_memory_s` (e la lettura iniziale da `GET …/rules`).
- `GET …/networks` 16m 6654 e 6992 leggono `d["entries"]` e `d["implicit"]`: `items` con `implicit`.
- `PUT …/impostazioni` (16n 7448, 7461): `PATCH …/backup/settings` con i campi in inglese, tutti
  espliciti.
- `…/file/$bk_b1/ripristina` (16n 7413, 16t 11884, 16u 12735, 16v 13717): `…/files/{name}/restore`;
  le letture della risposta (`nome`, `backup_di_sicurezza`, `avvisi`) passano a `name`,
  `safety_backup`, `warnings`.
- `POST …/esegui` (16n, 16q, 16r, 16s, 16t, 16u, 16v, f4b): `POST …/backup/run`; dove si legge
  `nome` dalla risposta → `name`.
- `PUT /platform/sip-tls` (16r 9492, 9497, 9945, 9965, 16s 10645, 16v 13492 e gli aiuti
  `tr_disable_restart`/`ts_tls_off`): `PATCH`, `restart` → `confirm_restart`; il 409 dei
  riferimenti (16r 9945) diventa `in_use` con `d["error"]["users"]`/`rows`; il 409 del riavvio da
  confermare (16r 9965) diventa `restart_required`.
- 16r 9859, 9862: sessione del tenant su `/platform/sip-tls` → v1 con 401.

Download: **nessuna sezione end-to-end scarica un backup** (`/platform/backup/file/…` compare solo
nei `…/ripristina`). Nessun download della pagina da lasciare sulla rotta del pannello.

Filtro della f4a: `packaging/test/in-container-test.sh:13990` (`f4a_routes=…`, tupla di
`startswith`): il Task 6 aggiunge `"/api/v1/platform/security"`, `"/api/v1/platform/backup"`,
`"/api/v1/platform/sip-tls"`.

## Step 3: dipendenze delle sezioni

`deps` di oggi (`in-container-test.sh:497`): `[16p]=16o [16q]=16p [16r]=16o [16s]=16o [16t]=16c
[16u]=16c [16v]=16c [f4a]=16c … [f4i]=16c [16n]=16k`, più `16[d-o]` → 16c di regola; tutte le 16x
chiedono la 16c.

| Sezione | Risorse di 8b che usa senza crearle | Chi le crea | In `deps`? |
|---|---|---|---|
| 16m | nessuna (crea reti e blocchi, li toglie) | — | sì (16c) |
| 16n | nessuna (esegue i suoi backup, `$bk_tmp` è suo) | — | sì (`[16n]=16k`) |
| 16o | aiuti `sec_*` (definizioni) | 16m (definizioni, che `skip_section` esegue) | non serve |
| 16p | `pv_events` (definizione della 16o) | 16o | sì |
| 16q | `bk_state_is`, `pv_events` (definizioni) | 16n, 16o | sì (`[16q]=16p` → 16o); 16n non serve (solo definizioni) |
| 16r | `$pv_dir` (fonte del certificato della 16o, `tr_set_source` la riporta a fine sezione) | 16o | sì (`[16r]=16o`) |
| 16s | stato del SIP TLS spento e senza riferimenti (`ts-tls-iniziale`) | stato iniziale, o la 16r che lo lascia spento | sì (`[16s]=16o`); senza la 16r lo stato è comunque spento |
| 16t, 16u, 16v | backup propri (`POST …/esegui` poi ripristino) | sé stesse | sì (16c) |
| f4b | eventi e blocchi propri, backup proprio | sé stessa | sì (16c) |
| f4c | eventi propri (`api` da 127.0.0.1) | sé stessa | sì (16c) |
| f4i | reti proprie, tolte da `f4i_restore` | sé stessa | sì (16c) |

Nessun file in `/root/` di una sezione è letto da un'altra (`/root/sec-*` solo 16m, `/root/bk-*`
solo 16n, `/root/tr-*` solo 16r). **Nessuna dipendenza da dichiarare nel Task 6.**

## Step 4: valori della f4j e comportamenti

### Valori

Grep sull'intero `in-container-test.sh` (20772 righe): `198.51.100.0/24` 0, `198.51.100.` 0,
`192.0.2.0/24` 0, `203.0.113.77` 0, `f4j` 0. `192.0.2.` compare 2 volte, entrambe nella f4g
(`192.0.2.173`, host del trunk del tenant `f4gtrunk`, righe 18546 e 18829): la f4g lo cancella
(«DELETE 204», caso 6) e non è un trunk IP approvato dalla piattaforma, quindi non entra nelle zone
implicite. `203.0.113.9` (`sec_spoof`, 16m) è un altro IP. Valori del piano confermati, nessun
cambio.

### Ordini di oggi

| Elenco | Ordine |
|---|---|
| Reti salvate | ordine d'inserimento (`settings.networks`, `push` in `add_network`) |
| Zone implicite | `127.0.0.0/8`, `::1/128`, poi gli host dei trunk approvati (`trunk_ips()`, ordine del runtime) |
| Blocchi | dal più recente (`sort {start: -1}` in `active_bans` e `ban_history`) |
| Eventi | dal più recente (`recent_events`: l'anello a rovescio); al più 500; `Remembered` non entra |
| File dei backup | dal più recente (`backup_names`: nomi a lunghezza fissa in ordine inverso) |

### Testi di `reason` delle zone implicite (`services/security.rs:188-207`)

- `127.0.0.0/8` e `::1/128`: «loopback: sempre fidato»
- host di un trunk approvato (`<ip>/32` o `/128`): «host di un trunk approvato: fidato per il
  rilevamento e per SIP»

### Come i test di oggi provocano i casi limite

| Caso | Come |
|---|---|
| Disco pieno | `ctx.free_space_override = Some(n)` sul `BackupCtx` (`backup/ops.rs:151`, preso con `state.backup.ctx(&state.mongo)`): usato da `backup_ops.rs:551` per il backup; il ripristino passa dallo stesso controllo (`check_space` del backup di sicurezza, `RestoreError::NoSpace`) |
| Backup o ripristino in corso | `BackupLock::try_acquire(&dir)` tenuto dal test (`backup_api.rs:488`, `backup_ops.rs:525`) |
| Archivio illeggibile | nessun test REST di oggi; `backup_ops.rs:587` scrive un file troncato (`&bytes[..len/2]`) con un nome valido; `backup_cli.rs:588` prova `FullRestoreError::Archive` |
| Ripristino non riuscito a metà | `ctx.fail_at = Some(FailPoint::CollectionSwap(1))` (`backup_api.rs:803`) |

### SIP TLS del container dopo la 16r

La 16r accende e spegne (con riavvio) più volte e a fine sezione rimette la fonte del certificato
della 16o (`tr_set_source "$tr_dir/orig.crt" "$tr_dir/orig.key"`, riga ~10070): **TLS spento, fonte
presente** (`panel`, i file di `direct_tls` in `$pv_dir`) se la 16o è girata. La f4j dipende solo
dalla 16c: con `E2E_SECTIONS=f4j` la fonte può mancare, quindi la ricarica del caso 11 dà 200
(fonte presente) o 422 (assente), come dice la spec.

## Contratti prodotti (per i Task 2-5)

- `api_v1::error`: `ApiError::operation_failed(message)` (500 `operation_failed`),
  `ApiError::restart_required(field: &'static str, message)` (409 `restart_required` col campo),
  `LockOut { ip }` → 409 `conflict` «Il salvataggio escluderebbe il tuo indirizzo <ip> dal
  pannello della piattaforma.»; `ServiceError::Failed` resta `internal`.
- `api_v1::extract`: `QUERY_FIELDS` + `zone`, `implicit`, `history`, `scope`, `source`, `ip`;
  `BODY_FIELDS` + `network`, `zone`, `sip`, `web_tenant`, `web_platform`, `provisioning`, `ip`,
  `duration_s`, `scope`, `sip_password`, `sip_scan`, `web_login`, `prov_scan`, `ban_base_s`,
  `ban_max_s`, `repeat_memory_s`, `scheduled`, `time`, `keep`, `include_voicemail`, `tenant`,
  `confirm_restart`.
- Moduli `api_v1::{platform_security, platform_backup, platform_sip_tls, docs}` (tutti `pub mod`),
  vuoti, in `all_routes()`; i primi tre con `Doc` in `openapi()`; `docs` senza `Doc`.
- `platform_auth::require_client_addr` (spostata da `security::rest`).
- `security::detector`: `Outcome::name()`, `EventRow::seq` (da 1, assegnato in `push_event`).
- `security::firewall::service_of`: `/api/v1/platform[/…]` → `WebPlatform`.
- Test: `api_v1_inventory::NOT_IN_OPENAPI: &[&str]`; i quattro `ROUTES` nuovi nell'array
  `modules` di `all_routes_contains_v1_routes` (Ruling 8).

### Costanti esposte per il Task 5

| Pezzo | Costante | Concretizzazione |
|---|---|---|
| 7a (71) | `crate::api_v1_config_inventory::OLD_ROUTES: [&str; 71]` (modelli `"METHOD /{tenant}/…"`) | `crate::api_v1_config_inventory::concrete(&str) -> String` |
| 7b (60) | `crate::api_v1_call_apps_inventory::OLD_ROUTES: [&str; 60]` (modelli) | `crate::api_v1_call_apps_inventory::concrete(&str) -> String` |
| 8a (27 + 9) | `crate::api_v1_provisioning_inventory::TENANT_GONE: [(&str, &str); 27]` e `PLATFORM_GONE: [(&str, &str); 9]` (metodo, percorso concreto) | già concrete |

Nomi e contenuto invariati: cambia solo la visibilità (`pub(crate)`, anche delle due `concrete`,
Ruling 10). `api_v1_legacy_inventory::old_lists_have_expected_sizes` le prova (lunghezze e nessun
doppione dopo la concretizzazione).

## Scostamenti dalla spec

1. **§17.2, campo `archive`**: non si fa (Ruling 5). Pannello e TUI leggono `nome`
   (`invalid_message`); la v1 distingue `Invalid { "nome" }` da `Malformed { "nome" }`.
   `services/backup.rs` non cambia. Da annotare nel JOURNAL.
2. **§24.1, sezioni toccate**: oltre alle undici della spec, gli aiuti convertiti cambiano anche
   la **16p** (`pv_events`, 2 chiamate) e la **f4c** (`sec_events`, `f4c_api_event_after`, che
   legge `d` come lista degli eventi). Il Task 6 converte `f4c_api_event_after` e il Task 7 (o 8)
   riprova 16p e f4c.
3. **`sec_ip_events_since`** (16m) confronta `e['at']` con un numero di secondi: con `at` RFC 3339
   il confronto va riscritto (non è una sola sostituzione di percorso).
4. **Download dei backup nell'end-to-end**: la spec prevede di separare i download della pagina
   da quelli della REST; nell'end-to-end non ce n'è nessuno.
