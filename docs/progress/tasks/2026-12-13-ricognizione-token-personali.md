# Ricognizione dei token personali (Fase 4, pezzo 10, Task 1)

Data: 2026-12-13. Spec: `docs/superpowers/specs/2026-12-13-phase4-personal-tokens-design.md` (§6-§11, §17-§19,
§24). Piano: `docs/superpowers/plans/2026-12-13-phase4-personal-tokens.md`, Task 1, con le ruling P1-P16
del ledger di pre-flight. Base: `48bc4a5`.

Metodo: il grafo di codebase-memory non indicizza i worktree (`not_indexed_dir`), quindi le ricerche sui
simboli sono fatte con grep e lettura dei sorgenti di questo worktree (identici a `develop`); letterali,
script e file non Rust con grep.

## Contratti consegnati

`Module::PersonalTokens` (23 moduli), `grantable_to_personal_tokens`, seed ACL 13, `TokenKind` e le
funzioni `*_of` di `app_token`, `PersonalTokenDoc` e la migrazione 6 degli utenti, i tipi del servizio
(`PersonalPrincipal`, `PersonalTokenRejection`, `limit_key`, costanti), `ScopeDenied`, le costanti e
`personal_token_actor` dell'audit, i quattro costruttori `ApiError` e `From<ScopeDenied>`, i campi di
`extract.rs`, i moduli v1 vuoti `me_tokens` e `personal_tokens`, i gusci dei file e dei test registrati.
Le firme esatte sono nel report del task (`task-1-report.md`, «Interfacce prodotte»).

## Step 1: punti di `V1Caller` per il Task 3

Ogni punto dove un nuovo `V1Caller::Personal` cambia il comportamento (il compilatore segnala solo i
`match` esaustivi: gli altri vanno rivisti a mano):

| Dove | Cosa fa oggi | Cosa serve |
|---|---|---|
| `api_v1/extract.rs` `enum V1Caller` (39) | `Session { principal, token }`, `Application(AppPrincipal)` | variante `Personal(PersonalPrincipal)` |
| `extract.rs` `audit_name` (52) | sessione: `user_id`; applicazione: `applicazione:<id>` | `personal_token_actor(user_id, token_id)` |
| `extract.rs` `level` (62) | sessione: `effective_level`/breakglass; applicazione: massimo delle `grants`, `Nessuno` se `!grantable_to_applications` | §7.2: `Nessuno` se `!grantable_to_personal_tokens`; `own` se `grants` è `None`; `min(voce, own)` altrimenti; mai breakglass |
| `extract.rs` `authenticate_bearer_value` (194) | solo `applications::authenticate_token`; `check_limits(state, token_id)` | scegliere per prefisso `yggt_`/`yggp_`; per i personali chiave `limit_key(id)`, `touch_last_used`, codici nuovi dopo il segreto senza rilevamento; `Unknown` -> `spawn_api_token_failure` |
| `extract.rs` `recheck_credential` (333) | `match` su `Application` (rilegge con `raw_token`) e `Session` | terzo ramo: rilettura del token personale con `raw_token`, stessi codici |
| `extract.rs` `impl FromRequestParts for V1User` (456) | `Session` -> `V1User`, `Application` -> `user_required` | `Personal` -> `session_required` (403) |
| `extract.rs` `V1Me` (nuovo) | non esiste | estrattore per `me`/`personal`: sessione o `Personal` con `me_access`, 403 `forbidden` altrimenti, applicazione `user_required` |
| `api_v1/credential.rs` `credential_body` (88-115) | `match` su `Session` e `Application`; `kind` stringa | ramo `Personal`: `kind: "personal"`, `user_id`, `username`, `token {id, prefix, expires_at}`, `me_access`, `extension` |
| `api_v1/mod.rs` `probe_router` (1063) | `match` su `Session`/`Application` -> stringa `caller` | ramo `personal` |
| `events/ws.rs` `credential_key` (216) | `token:<id>` / `user:<user_id>` | `personal:<token_id>` (limite di 10 connessioni per credenziale già in `events/bus.rs`, `MAX_CONNECTIONS_PER_CREDENTIAL`) |
| `events/ws.rs` `expiry_of` (224) | `let V1Caller::Application(app) = caller else { return None }` | gestire `Personal` (`expires_at` obbligatoria): è un `let ... else` che **non** segnala il ramo nuovo |
| `services/events.rs` test (76) | helper `app()` costruisce `V1Caller::Application` | solo i `match`/costruzioni dei test, se servono |
| `services/events.rs` `types_for`, `numbers_visible` | usano `caller.permits(...)` | nessun cambio se `level` è giusto; verificare `numbers_visible` (`PersonalData: Lettura`) |
| `api_v1/webhooks.rs` `numbers_visible_to` (513) | costruisce `V1Caller::Session { token: String::new() }` | nessun cambio (sessione), ma `Webhooks` resta sotto `Applications`, mai concesso ai token |
| `services/call_control.rs` `scope_of` (87), `services/presence.rs` `scope_of` (98) | `permits(...).then_some(All)` senza `match` | Task 3 step 4: `Personal` -> `None` provvisorio; Task 4: `Only`/`ScopeDenied` |
| `webhooks/registry.rs` (70) | solo commento su `V1Caller::level` | nessuno |
| `services/config_audit.rs` (3), `api_v1/{provisioning,contacts,cdr}.rs` | commenti su `audit_name` | nessuno |

Guardie su `Session` fuori da `V1Caller`: `ui_auth.rs` (sessione del pannello, non toccata dal Task 3).

### Chiusure del WebSocket (`events/ws.rs`)

- `Close::of_rejection(&ApiError)` (165) traduce **per `error.code`**: `token_expired`, `token_revoked`,
  `application_disabled`, `rate_limited` (4429), `internal` (1011); ogni altro codice -> 4401
  `unauthenticated`. Le costanti sono `Close::TOKEN_EXPIRED`, `TOKEN_REVOKED`, `APPLICATION_DISABLED` (150-153).
- Usata in due punti: primo messaggio `auth` (553, dopo `authenticate_bearer_value`) e `recheck` (583, dopo
  `recheck_credential`). `authenticate_ws_upgrade` (intestazione/cookie) rifiuta con la risposta HTTP di
  `ApiError`.
- Per i codici nuovi del Task 3: aggiungere `Close::USER_DISABLED` (4401 `user_disabled`) e
  `Close::TOKEN_NOT_ALLOWED` (4401 `token_not_allowed`), le due righe in `of_rejection` e in
  `close_values` (test a 850); `password_change_required` oggi ricade su `unauthenticated` (4401), come per la
  sessione (`recheck` la scarta con `.filter(!must_change_password)`): decidere nel Task 3 se dargli un
  codice proprio (la spec §11.5 elenca solo i due nuovi). `expires` è calcolato da `expiry_of` a ogni
  `set_credential` (404): chiusura 4401 `token_expired` allo scadere (437).

### Pannello (`ui_auth.rs`, solo Task 6)

- `UI_PAGES` dichiarata a 95, `UI_SERVER_FNS` a 559. Le pagine `TenantSelf` dei contatti personali stanno a
  489-540 (`/{tenant}/admin/me/contacts…`, operazione `ui.personal_contacts…`) e le server function a 1964-2022
  (`/api/personal_me` ecc., `access: UiAccess::TenantSelf`, `probe_body: "tenant=acme"`).
- `ui_permissions` è a 2996 (letterale completo di `yggdrasil_ui::server::Permissions` a 3010; test con
  letterale a 3859). Altri letterali di `Permissions` solo nei test di `yggdrasil-ui`
  (`tests/it/{manage,routing_pages}.rs`) e `Permissions::all` in `yggdrasil-ui/src/server/manage.rs` (80).
- Icona: `KeyRound` è già importata in `yggdrasil-ui/src/layout.rs` (34, usata a 1074) e in
  `pages/users.rs` (41): nessun `Key` da aggiungere.

### Test che contano moduli o versioni

Cambiati nel Task 1: `yggdrasil-acl` (`module.rs` test `all_lists_every_module_once_in_order`,
`presence_module`, `module_serializes_as_the_variant_name`; `grants.rs` `applications_and_users_not_grantable`,
`module_all_has_twenty_two` -> `twenty_three`; `tests/it/seed.rs`: elenchi delle versioni applicate con 13),
`yggdrasil-auth/tests/it/migrations.rs` (`.last()` con `version == 5` -> ricerca della versione 5), e per la
ruling P1 le asserzioni sui moduli non concessi alle applicazioni in `api_v1_applications::modules_catalog_flags_grantable`,
`applications_service::create_above_own_is_forbidden` e `tui_channel::applications_ops_follow_permissions`
(`- 2` -> `- 3`); per la ruling P2 `api_v1_inventory::all_routes_contains_v1_routes` (due `ROUTES` nell'elenco).
Non cambiano perché dipendono da `Module::ALL.len()`: `api_v1_users`, `users_service`, `roles_service`,
`api_v1_applications` (permissions), `services/roles.rs`. Non toccati: `MATRIX.len() == 22` in
`api_v1_extensions` e `api_v1_sounds_apps` (non sono i moduli RBAC). Da aggiornare nel Task 7:
`op_name_is_the_wire_tag_for_every_variant` (244 -> 251). Controlli e2e che contano seed e moduli: Task 8 (P7).

## Step 2: valori per la `f4l` (verificati con grep il 2026-12-13)

Valori del piano **confermati**, nessuna deviazione dalla spec §24 salvo le scelte qui sotto.

| Voce | Valore |
|---|---|
| `f4l` e `/root/f4l-*` | liberi (nessun riscontro in `in-container-test.sh`, `sipp/run.sh`, `/root`) |
| Interni liberi con telefono `vmphone.py` | A = **210** (porta **5129**), B = **211** (porta **5130**); `21x` e le porte 5129-5139 non compaiono in nessuno script. Usati finora: 147-158, 160, 166-169, 173-174, 182, 184, 201; porte 5098-5100, 5111-5128. Il 202-206 che compare nello script sono codici HTTP o altri numeri, non interni |
| Nomi dei telefoni | `f4l-210`, `f4l-211` (come `f4e-156`) |
| Avvio telefono | `sipp_relay tel pystart <nome> vmphone.py --pbx "$pbx" "--user=$user" "--password=$password" --port <porta> --name <nome>`, poi `check "REGISTER ..." f4e_ctl tel <nome> reg` (la `f4l` definirà `f4l_ctl` come `f4e_ctl`: `sipp_relay <box> ctl <nome> <seq> <comando>`, id da un file `$f4l_seq_file`) |
| Risposta di B | `f4e_ctl tel f4e-157 answer` (modo `ring`: squilla finché non riceve `answer`), oppure `mode answer` come `f4e-158`; comandi `call <numero> <secondi>`, `answer`, `mode`, `reg`; fine con `sipp_relay tel stop <nome>` |
| Client WebSocket | `f4c_ws_start <nome> …` (`python3 /root/f4c-ws.py --url ws://127.0.0.1:8080/api/v1/events --out /root/f4c-<nome>.jsonl --header-file <file> --subscribe '*' --timeout N`), `f4c_ws_wait <nome> '<espressione>' <secondi>`, `f4c_ws_stop`; il primo messaggio `auth` si manda con `send_json({"type": "auth", "token": token_of(a.auth_file)})` (riga 15578, opzione del client senza `--header-file`). Va letto `f4c-ws.py` prima di riusarlo |
| `tenant-admin` e `privacy-admin` da piattaforma (f4k) | `POST /api/v1/platform/tenants/$tenant_slug/users` (`{"username":…,"display_name":…}`, risposta con `user.id` e `generated_password`), poi `PUT /api/v1/platform/tenants/$tenant_slug/users/<id>/roles` con `{"roles":["tenant-admin","privacy-admin"]}`; login con la password generata, cambio con `POST /api/v1/me/password`; ripristino con `PUT …/roles {"roles":[]}` e `DELETE /api/v1/users/<id>` |
| Pagine del pannello | `ui_request <nome> -H "Cookie: $cookie" -H 'Accept: text/html' "$ui_base/$tenant_slug/admin/<pagina>"` (corpo in `/root/ui-<nome>.body`, stampa il codice HTTP); i filtri delle sezioni usano wrapper `f4x_*` come `f4b_req` |
| Operazioni della TUI | `f4a_tui <nome> <utente> <password> '<JSON op>' '<espressione Python su r>'` (e `f4b_tui`): `tui_input` con `{"Login":{tenant,username,password}}` + `{"Call":{"id":1,"op":{"op":"…"}}}`, `tui_raw … "$tui_bin" tui --raw`, `tui_reply`; la `f4l` ne scriverà una uguale (`f4l_tui`) |
| Filtro dei prefissi della f4a | riga 14067 (`f4a_routes=…`): la lista `startswith((… "/api/v1/platform/webhook-networks"))` va estesa con `"/api/v1/me/tokens", "/api/v1/personal-tokens"` (Task 8) |
| `e2e_select` | riga 507: aggiungere `[f4l]=16c` dopo `[f4k]=16c`; i nomi noti (509) e l'elenco in testa (19, riga di documentazione) vogliono `f4l` dopo `f4k` |
| Parametri della f4k da non riusare | chiamante 0699887766 (anche la f4c), porte 18100-18101, interno 201 (porta 5128) |

## Scostamenti dalla spec

- Nessuno sui Valori. Precisazioni: `ScopeDenied` sta in `services::call_control` come da brief; il
  documento `PersonalTokenDoc` omette dal salvataggio `label`, `last_used_at`, `revoked_at`, `revoked_by`
  quando sono `None` (come `AppTokenDoc`), mentre `grants: None` si salva `null` (spec §8.2);
  `password_change_required` per il WebSocket non ha una chiusura propria (vedi sopra).
- I file di test vuoti dei Task 2, 3, 5 e 6 hanno una riga di commento di modulo (un file davvero vuoto
  fa fallire `cargo fmt --check`).
- Il passo «vedere fallire» (Step 4) non è stato eseguito: i contratti e i test sono stati scritti insieme
  (vedi il report).
