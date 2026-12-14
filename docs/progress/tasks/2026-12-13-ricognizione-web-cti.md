# Ricognizione della Web CTI (Fase 4, pezzo 11, Task 1)

Data: 2026-12-13. Spec: `docs/superpowers/specs/2026-12-13-phase4-web-cti-design.md`. Piano:
`docs/superpowers/plans/2026-12-13-phase4-web-cti.md`, Task 1, con le Ruling P1-P17 del pre-flight.
Base: `e62c64a`.

Metodo: tipi e chiamate con codebase-memory e lettura dei sorgenti; letterali, script e sorgenti di
test con grep e lettura.

## Esito in breve

| Voce | Esito |
|---|---|
| Modulo `WebCti` | in fondo a `Module::ALL` (`[Module; 24]`), nome JSON `WebCti`; `grantable_to_applications` falso, `grantable_to_personal_tokens` vero (la regola di oggi dei token personali nega solo `Users`, `Applications`, `PersonalTokens`: `WebCti` è già concedibile, serve solo il test) |
| Seed | versione 14 (`WEB_CTI_GRANTS`, `WEB_CTI_MODULES`, `grant_web_cti_to_builtin_roles`, `revoke_web_cti_from_all_roles`); `tenant_admin()` e `privacy_admin()` del seed 1 non cambiano: le grant dei moduli nuovi si aggiungono con i passi successivi (come per le versioni 2-13), il seed 1 resta a sei moduli |
| `OwnExtensionRoute` | in `yggdrasil-acl/src/permission.rs` accanto a `PanelRoute`, `#[derive(Debug)]` (non `Clone, Copy`, come da Produces), esportata da `lib.rs` |
| `in_snapshot` | `pub(crate)` in `services/call_control.rs`, senza altre modifiche |
| Porte e interni dell'e2e | 212-214, 5131-5133, `f4m`, `/root/f4m-*` **liberi** (nessun riscontro in `in-container-test.sh` né in `sipp/run.sh`): i valori del piano restano |
| Varco provvisorio (P15) | le 15 server function rispondono «servizio non disponibile» dopo `require_web_cti`; le due rotte interne 503 «non disponibile» senza autenticazione; li chiudono i Task 3 e 4 |
| Scostamenti dalla spec | quattro, in fondo |

## Step 1: ricognizione del codice

### WebSocket degli eventi (modello del Task 4)

- `events/ws.rs::events_ws` (axum, `WebSocketUpgrade`): prima dell'upgrade si abbona ai
  `credential_notices` del bus (`bus.credential_notices()`: un avviso che arriva mentre si legge la
  credenziale non va perso), poi `authenticate_ws_upgrade` (Bearer, `Authorization`, `Origin` per la v1),
  poi `bus.try_connect(slug, chiave)` che dà il posto (`ConnectionGuard`) o 429. La chiave della v1 è
  `credential_key(&caller)`; per la Web CTI il piano fissa `cti:<user_id>` e `try_connect_limited`
  (P17). `MAX_CONNECTIONS_PER_CREDENTIAL = 10`, `MAX_CONNECTIONS_PER_TENANT = 200` in `events/bus.rs`.
- Il WebSocket della v1 **non** legge il cookie di sessione: la sessione del pannello si legge in
  `ui_auth::authenticate_tenant` (privato) o in `crate::auth::tenant_principal(state, slug, db, valore)`
  (pubblico, `auth.rs`): per questo il Task 4 fa i controlli del §10.2 a mano (P8).
- Controllo d'origine: `ui_auth::cross_site_headers(&HeaderMap, &Uri) -> bool` (pubblico): vero con
  `Sec-Fetch-Site` diverso da `same-origin`/`none`, o con un `Origin` che non combacia con `Host`
  (schema compreso); senza `Origin` e senza `Sec-Fetch-Site` è falso.
- Chiusura con codice e motivo: `struct Close { code, reason }` con costanti (`SHUTTING_DOWN` 1001
  `shutting_down`, `UNAUTHENTICATED` 4401, `LAGGED` 4410, `TOO_MANY_CONNECTIONS` 4429, …) scritta con
  `Message::Close(Some(CloseFrame { code, reason }))` in `Connection::run`. La Web CTI ha le sue:
  4401 `session_ended`, 4403 `forbidden`, 1008 sul messaggio del client, 1001 allo spegnimento.
- Ciclo `serve`: `tokio::select!` con `biased`, in ordine spegnimento (`state.shutdown.cancelled()`),
  scadenza, avvisi sulle credenziali (`next_notice`: `Lagged` → rilettura), `recheck.tick()` periodico,
  inattività, ping, frame del client, eventi (`next_event`; `RecvError::Lagged` → chiusura `LAGGED` nella
  v1, `resync` nella Web CTI; `RecvError::Closed` → `INTERNAL`). Gli eventi si leggono con
  `bus.subscribe()` (`broadcast::Receiver<Arc<PublishedEvent>>`).
- Bus: `bus.snapshot(tenant).available`, `bus.extension_state(tenant, numero) -> Option<ExtensionStateData>`
  (`None` se `!available`), `bus.set_available`.

### `ExtensionStateData` e viste delle chiamate

- `events::model::ExtensionStateData { extension, name, registered, status: ExtensionStatus
  (offline|idle|ringing|busy, snake_case), ringing, dnd, desk }` (`Debug, Clone, PartialEq, Serialize`).
- La vista `full` di una chiamata (`CallEventView`, `events/model.rs`): `id` (linkedid), `direction`
  (`inbound|outbound|internal`), `started_at`, `answered_at`, `caller`, `callee` (`PartyView`: `kind`
  `extension|external|tenant_number`, `number`, `name`, `e164`, `country`, `contact`), `answered_by`
  (interno), `ended_at`, `total_ms`, `talk_ms`, `outcome`, `incomplete`. **Non** ha `state` né
  `consultation`: lo stato (`Ringing|Talking|Consulting|Transferring`, `ControlState` in
  `calls/session.rs`) e la consultazione vengono dal registro dei comandi (`CallHandle`).
- `ControlledCallView { id, origin, state, held_by: Option<String>, consultation, call: Option<Value> }`
  (`services/call_control.rs`): l'attesa **non** è uno stato (`ControlState` non ha `Held`): è
  `held_by.is_some()` con `Talking`. Il `Held` della Web CTI si ricava da lì, e `held_by_me` da
  `held_by == Some(interno)`. `CallHandle.held_by` è pubblico e si legge con
  `state.services.calls().find(slug, id)` (P8, P17).
- `in_snapshot(call: &Value, extension)` guarda `caller`, `callee` (parte `extension` col numero) e
  `answered_by`: è solo la visibilità, quindi `pub(crate)` (Produces del Task 1).
- `valid_target(to)`: `^\+?[0-9*#]{1,32}$` (`call_control.rs:107`).

### Permessi, server function, backend

- `ui_auth::ui_permissions(roles, elevated)` costruisce `Permissions` (un campo per modulo); i
  letterali completi di `Permissions` sono due, entrambi in `ui_auth.rs`: la funzione e il test
  `mixed_roles_take_the_highest_level_per_module` (gli altri usano `..Default::default()` o
  `Permissions::all`). `Permissions::all` è in `yggdrasil-ui/src/server/manage.rs`.
- `ManageBackend` è costruito **solo** in `ui_manage.rs` (`MANAGE_BACKEND`): un campo per
  sottoinsieme (`presence: crate::ui_presence::BACKEND`, …); il campo nuovo è `cti`.
- `UI_SERVER_FNS` (`ui_auth.rs`): `UiServerFn { path, access, operation, probe_body }`, percorsi
  `/api/<endpoint>`; le funzioni `Tenant(..)` chiamano `require_tenant_principal(tenant, permesso)`.
  Il nuovo `require_web_cti(tenant)` è `require_tenant_principal(tenant, WEB_CTI_SCRITTURA)` e dà
  `(AppState, TenantContext, TenantPrincipal)` (P7).
- `tests/ui_server_fn_access.rs` legge `UI_SERVER_FNS` (righe 615, 626, 835) e chiama ogni voce non
  pubblica senza cookie e con un utente senza permesso; i suoi test si selezionano coi nomi
  (`declared_server_fns`, `tenant_self`): il filtro `ui_server_fn_access` non seleziona nulla (P2).
- Test che contano moduli, seed, `UI_SERVER_FNS`, `PanelRoute` (cambiati dal Task, P1):
  `yggdrasil-acl` `module.rs` (`all_lists_every_module_once_in_order`, `personal_tokens_module`,
  serializzazione), `grants.rs` (`applications_and_users_not_grantable`,
  `grantable_to_personal_tokens_excludes_identity_modules` 20 → 21, `module_all_has_twenty_four`),
  `tests/it/seed.rs` (vettori `[…, 13]` → `[…, 13, 14]`, test del seed 14);
  server `api_v1_applications::modules_catalog_flags_grantable`,
  `api_v1_users::modules_carry_personal_token_flag`, `applications_service` (elenco dei moduli
  concedibili) e `tui_channel::applications_ops_follow_permissions` (non concessi 3 → 4). Fuori dalle
  Ruling P1, ma stessa natura (moduli non concessi alle applicazioni): gli ultimi due. I conteggi di
  `UI_PAGES` non cambiano (la voce la aggiunge il Task 6).
- Inventari che iterano le `PanelRoute` (scostamento 4): `api_v1_inventory::every_panel_route_exists_and_refuses_bearer`
  (rotte parametriche = esattamente le sei dei file), `api_v1_provisioning_inventory`,
  `api_v1_call_apps_inventory::panel_routes_stay`, `api_v1_legacy_inventory`, `self_routes`.

### Icona

`layout.rs` importa già `Phone` e `PhoneCall` da `lucide-leptos` (`Phone` è l'icona di
`NavIcon::Extensions`): per «Il mio telefono» (Task 6) basta `PhoneCall`, nessuna icona da aggiungere
alla libreria.

### Modifiche del Task 1 non nel piano alla lettera

Vedi «Scostamenti».

## Step 2: ricognizione end-to-end

Su `packaging/test/in-container-test.sh` e `packaging/test/sipp/run.sh` (grep del 2026-12-13):

- `\b212\b`, `\b213\b`, `\b214\b`, `\b5131\b`, `\b5132\b`, `\b5133\b`, `f4m`, `/root/f4m-`: **nessun
  riscontro**. Valori della f4m confermati: interni **212** (A, mario), **213** (B, anna), **214**
  (C), telefoni `vmphone.py` `f4m-212`/`f4m-213`/`f4m-214` sulle porte **5131**, **5132**, **5133**,
  ruoli `f4m-scrivania`, `f4m-chiave`, `f4m-contatti`, utenti `f4m-mario`, `f4m-anna`, `f4m-luca`,
  `f4m-nessuno`, file `/root/f4m-*`, variabili `f4m_`. La f4l usa 210/211 e 5129/5130.
- Selezione sezioni: `e2e_select` (riga 509) con `deps=(… [f4l]=16c …)` (512) e l'elenco `known`
  (514); l'elenco in testa è alla riga 19 (e il blocco di commenti delle sezioni vicino alla 100). La
  f4m aggiunge `[f4m]=16c`, `f4m` a `known` e all'elenco in testa.
- f4l (riga 21981): ruolo con `POST /api/v1/roles` (`f4l-scrivania`, grants JSON), utenti con
  `POST /api/v1/users` (`f4l_user`: risposta con `user.id` e `generated_password`), legame con
  `PUT /api/v1/extensions/<n>/user` (`{"user_id": …}`), login con `f4l_login` (form
  `tenant_login`, cookie `ygg_session` da `session_cookie`), **cambio della password iniziale** con
  `POST /api/v1/me/password` (`f4l_pw_body`) usando il cookie della sessione limitata: 204. Interni con
  `POST /api/v1/extensions`, poi attesa del reload (`reload_ok_since`), `ari_endpoint_exists` e
  `f4l_contexts_ok` (i context di click-to-call), telefoni con `sipp_relay tel pystart <nome>
  vmphone.py --pbx "$pbx" --user=… --password=… --port … --name …` e `f4l_ctl tel <nome> reg`.
- `ui_request <nome> <curl…>` (riga 1910): corpo in `/root/ui-<nome>.body`, intestazioni in
  `.headers`, stampa il codice HTTP; `ui_base=http://127.0.0.1:8080`. Una server function si chiama con
  `curl -X POST -H 'Content-Type: application/x-www-form-urlencoded' --data … $ui_base/api/<endpoint>` più
  `Cookie` e `Origin` (il controllo d'origine delle POST); una pagina del pannello è un `GET` con il
  cookie (la f4l legge le pagine con `ui_request` e `grep` del corpo).
- Telefoni: `vmphone.py` con comandi `reg`, `answer`, `mode answer` (risposta automatica: f4e
  `f4e_ctl tel f4e-158 mode answer`, riga 17411), `pystart`/`stop` via `sipp_relay`; il provider
  esterno è `sipp_relay prov pystart f4e-pv vmphone.py … --port 5060` (f4e riga 17242).
- Segreteria (f4h, riga 19498): casella con `PATCH /api/v1/extensions/<n>/voicemail`
  (`enabled`, `pin`, `email`) e un messaggio lasciato dal provider mentre l'interno è occupato; da lì il
  messaggio si legge con `GET /api/v1/voicemail-boxes/<n>/messages`.
- Directory dei telefoni (sezione `dv`, riga 13067): `dv_settings` compone il JSON (`enabled`,
  `extensions`, `shared`, `personal`, `max_entries`, `refresh_min`, `outside_prefix`) e `dv_put`/`v1d`
  lo scrivono con `PATCH /api/v1/provisioning/directory`; `GET` allo stesso percorso lo legge: è la
  base del caso 9 (rubrica aziendale pubblicata o no).
- `/root/f4c-ws.py` (riga 15365): opzioni `--url`, `--header-file`, `--cookie-file`, `--origin`,
  `--header`, `--out`, `--close-file`, `--subscribe`, `--until`, `--timeout`. Il file di
  `--cookie-file` contiene **una riga** `ygg_session=<valore>` (il client scrive `Cookie: ` più il
  contenuto, senza a capo): la f4c lo crea con `printf '%s\n' "$cookie" >"$tmp/cookie-privacy.txt"` sotto
  `umask 077`; `--origin` aggiunge `Origin: <valore>`. Il client è pensato per la v1 (parla in `event`/
  `snapshot`): per i messaggi `hello`/`changed` della Web CTI il Task 7 legge il file `--out`, che
  contiene un messaggio per riga.
- Estrazione del client: la f4l fa `sed -n "/^cat >\/root\/f4c-ws.py <<'PYEOF'\$/,/^PYEOF\$/p" "$0" | sed '1d;$d' >/root/f4l-ws.py`
  (riga 22190 circa): la f4m ripete la riga con `/root/f4m-ws.py`.
- Conteggi che il Task 7 aggiorna (P12): regex `8,9,10,11,12,13$` in 16t (11422), 16u (12325), 16v
  (13207), «23 moduli» in f4a, f4e, f4f (verificati nel pre-flight).

## Scostamenti dalla spec e dal piano

1. **Seed 1**: il brief (Valori) nomina anche `tenant_admin()` e `privacy_admin()` del seed 1;
   non c'è nulla da cambiare lì: i due ruoli del passo 1 hanno sei grant fisse e ogni modulo nuovo
   arriva con il suo passo (14 per `WebCti`). Nessun effetto.
2. **Test fuori dalle Ruling P1**: `applications_service` (elenco dei moduli concedibili) e
   `api_v1_users::modules_carry_personal_token_flag` (`grantable_to_applications` e personale divisi
   per `WebCti`) elencano i moduli non concessi alle applicazioni in modo esatto: aggiornati nello
   stesso modo di P1, una riga ciascuno.
3. **`SHARED_NOT_PUBLISHED`** non è in `MANAGE_MESSAGES`: non è un errore del backend ma il testo che
   la pagina mostra con `available: false` (P3 chiede i 14 testi del §19; la quindicesima costante
   del test `error_texts_match_spec` è solo confrontata con la spec).
4. **Inventari delle `PanelRoute`**: `api_v1_inventory::every_panel_route_exists_and_refuses_bearer`
   pretende che le rotte con parametri siano esattamente le sei dei file e che ogni rotta risponda 200
   col cookie e 401 col solo Bearer. Le due rotte `/{tenant}/cti/…` (provvisorie, 503 senza
   autenticazione, P15) sono dichiarate e controllate come tali, ma tolte dal confronto: le prova
   `cti_routes` del Task 4 (Bearer 401, origine, cookie). Task 5 (che tocca questo file) può rimetterle
   nel ciclo quando il Task 4 le ha chiuse.
5. **`PermissionDeclaration`**: `ui_routes_declared::tenant_entries_have_a_matching_permission_declaration`
   vuole una `PermissionDeclaration` con la stessa operazione per ogni `UiServerFn::Tenant`: le 15 voci
   `ui.cti.*` (`WebCti: Scrittura`, `POST /api/ui_cti_<azione>`) stanno in `ui_cti.rs`, accanto ai
   corpi provvisori che il Task 3 sostituisce senza toccarle.
