# Prova WebRTC su Asterisk e ricognizione (Fase 4, pezzo 12a, Task 1)

Data: 2026-12-14. Spec: `docs/superpowers/specs/2026-12-14-phase4-webrtc-design.md` (§9, §10, §11, §12,
§25). Piano: `docs/superpowers/plans/2026-12-14-phase4-webrtc-a.md`, Task 1 (Dubbi 1-5 dei Global
Constraints). Ledger: Ruling P1-P20 del pre-flight.

## Esito in breve

| # | Dubbio | Esito | Scelta |
|---|---|---|---|
| 1 | `.` nel nome dell'endpoint | **VA**: registrazione via `/ws`, `Dial`, `PJSIP_AOR`, hint, canale, ARI | `WEB_DEVICE_SUFFIX = ".web"`; ripiego `~web` non serve |
| 2 | contatto tolto alla chiusura del WebSocket | **VA**: contatto tolto subito (< 0,2 s) sia con il frame di chiusura sia con una chiusura TCP brusca | il proxy chiude solo il socket verso Asterisk; nessun `REGISTER` `Expires: 0` |
| 3 | sfida solo MD5 | **VA**: una sola sfida `Digest … algorithm=MD5,qop="auth"`; `pjsip show auth`: `supported_algorithms_uas : MD5` | il digest del proxy accetta solo MD5 |
| 4 | `res_pjsip_transport_websocket` | **VA**: nel tarball e `Running` | il Task 3 lo aggiunge a `REQUIRED_MODULES` e al README; nessuna nuova build |
| 5 | `Upgrade` in `behind_proxy` | **VA**: `serve::with_client_info` mette `client_addr_layer` sopra tutto `app_router` (che contiene `cti_routes::router`) | nessuno spostamento; il punto 7 legge `ClientScheme`/`ClientAddr` dalle estensioni |

Nessun ripiego: la spec non cambia nei §10.1, §11.8, §12. Una precisazione per la f4n e il Task 5
(sotto, «Avvertenze»): Asterisk scrive l'impronta come `a=fingerprint:SHA-256` (maiuscolo).

## Ambiente della prova

- Asterisk 22.11.0 del tarball `asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz`, estratto
  in un container Debian 12 (`DEBIAN_IMAGE`) senza rete, nome `ygg-spike-webrtc-<pid>`, `--rm`.
- File: `packaging/test/sipp/spike-webrtc/` (`run.sh`, `inside.sh`, `Dockerfile`, `pjsip.conf`,
  `extensions.conf`, `spike.py`, `README.md`). `http.conf` come quello del supervisore
  (`enabled = yes`, `bindaddr = 127.0.0.1`, `bindport = 8088`); `transport-ws` come il §9.2
  (`protocol = ws`, `bind = 127.0.0.1`); `acme-166.web` endpoint/auth/aor con i valori del §9.3
  alla lettera; telefoni `acme-166` e `acme-167` UDP con contatti statici.
- Comando: `packaging/test/sipp/spike-webrtc/run.sh` → `RIEPILOGO: 0 FAIL` (45 `PASS`). Il
  ripiego si prova con `run.sh '~web'` (non eseguito: il Dubbio 1 è passato).
- Il log di Asterisk ha solo gli errori `getaddrinfo`/`Unable to lookup` del container senza rete
  e i moduli opzionali che declinano il caricamento: nessun avviso sulle sezioni della prova
  (`auth_type = userpass` accettato senza deprecazioni, `transport-ws` senza porta accettato).

## Prove e righe salienti

### Dubbio 4 — modulo

```text
$ tar tzf asterisk-build/dist/asterisk-22.11.0-linux-x86_64.tar.gz | grep transport_websocket
./modules/res_pjsip_transport_websocket.so
asterisk -rx 'module show like transport_websocket'
res_pjsip_transport_websocket.so  PJSIP WebSocket Transport Support  0  Running  core
asterisk -rx 'pjsip show transports'
Transport:  transport-ws  ws  0  0  127.0.0.1:5060
```

Nel tarball ci sono anche `res_http_websocket.so`, `res_srtp.so`, `res_rtp_asterisk.so`,
`func_pjsip_aor.so`. `pjsip show endpoint acme-166.web` con `webrtc = yes`: `media_encryption dtls`,
`dtls_setup actpass`, `ice_support true`, `use_avpf true`, `rtcp_mux true`,
`dtls_auto_generate_cert Yes`, `dtls_verify Fingerprint` (DTLS e ICE presenti, §9.1).

### Dubbio 3 — sfida

```text
HTTP/1.1 101 Switching Protocols / Sec-WebSocket-Protocol: sip
sfide WWW-Authenticate: 1
  Digest realm="asterisk",nonce="…",opaque="…",algorithm=MD5,qop="auth"
pjsip show auth acme-166.web: supported_algorithms_uac : MD5 / supported_algorithms_uas : MD5
```

`realm` è `asterisk` (predefinito di `res_pjsip`) e la sfida porta `opaque`: il digest del proxy
(Task 5) deve conservare `opaque` così come lo manda il browser. Anche l'`INVITE` dal browser è
sfidato (`401`, poi `100`, `200` con l'`Authorization` MD5 `qop=auth`).

### Dubbio 1 — nome con il punto

```text
PASS Dubbio 1: REGISTER via /ws con digest -> 200
Contact: acme-166.web/sip:yuh3dhs0@127.0.0.1:60876;tran…   NonQual
GET /ari/endpoints/PJSIP → {"technology":"PJSIP","resource":"acme-166.web","state":"online"}
GET /ari/endpoints/PJSIP/acme-166.web → 200 online
SPIKE YGG_WEB=[&PJSIP/acme-166.web]          (PJSIP_AOR(acme-166.web,contact) non vuoto)
canali: PJSIP/acme-166-00000003, PJSIP/acme-167-00000002, PJSIP/acme-166.web-00000004
Dial(PJSIP/acme-166.web,8) diretto, 486 dal browser → DIALSTATUS=BUSY
SPIKE CALLER=166 CHANNEL=PJSIP/acme-166.web-…  (set_var YGG_CALLER=166 sul canale del browser)
```

Il nome del canale `PJSIP/acme-166.web-xxxxxxxx` si divide con `rsplit_once('-')` come previsto
(§10.1): endpoint `acme-166.web`, identificatore `166.web`.

### Squillo del §9.4 e hint del §9.5

Browser **non registrato** (prima della registrazione e dopo la chiusura):

```text
Executing [166@phones:1] Set("PJSIP/acme-167-…", "YGG_WEB=") in new stack
SPIKE YGG_WEB=[]
Executing [166@phones:3] Dial("PJSIP/acme-167-…", "PJSIP/acme-166,8") in new stack
SPIKE DIALSTATUS=BUSY      (il telefono risponde 486: esito del solo telefono)
```

Nessun avviso nel log che citi il dispositivo. Browser **registrato**: squillano entrambi (il
telefono UDP riceve l'`INVITE`, il browser l'`INVITE` via WebSocket); il browser risponde `180` e
`200` → Asterisk manda `ACK` al browser e **`CANCEL`** al telefono; il chiamante riceve `200`; al
riaggancio del chiamante il browser riceve `BYE`.

Hint `exten => 166,hint,PJSIP/acme-166&PJSIP/acme-166.web`:

| Momento | `core show hint 166` |
|---|---|
| browser non registrato (telefono libero) | `State:Idle` (UNAVAILABLE cede a NOT_INUSE) |
| browser registrato, libero | `State:Idle` |
| squillo | `State:Ringing` |
| browser in conversazione | `State:InUse` |
| dopo la chiusura | `State:Idle` |

`exten => 168,hint,PJSIP/acme-166.web` da solo e non registrato: `State:Unavailable`.

### SDP verso il browser (`INVITE` in entrata)

```text
m=audio 20698 UDP/TLS/RTP/SAVPF 8 0 101
a=setup:actpass
a=fingerprint:SHA-256 49:A8:…
a=ice-ufrag:… / a=ice-pwd:…
a=rtpmap:8 PCMA/8000 / a=rtpmap:0 PCMU/8000 / a=rtpmap:101 telephone-event/8000
a=rtcp-mux, a=group:BUNDLE audio-0, a=mid:audio-0, a=rtcp-fb:* transport-cc
```

Nessun `m=video`. Codec solo PCMA/PCMU più `telephone-event` (DTMF RFC 4733).

### `INVITE` dal browser con l'SDP finto

Offerta finta del §25 (`UDP/TLS/RTP/SAVPF 8 0`, `a=fingerprint:sha-256`, `a=setup:actpass`,
`a=ice-ufrag`/`ice-pwd`, un candidato host, `a=rtcp-mux`, PCMA/PCMU): risposte `401`, `100`, `200`;
SDP di risposta `m=audio … UDP/TLS/RTP/SAVPF 8 0`, `a=setup:active`, PCMA/PCMU. `BYE` dal browser
→ `200`. Nessun media: DTLS e ICE non si completano (atteso, Ruling 25), la segnalazione sì.

### Dubbio 2 — chiusura

```text
PASS Dubbio 2: contatto tolto entro 5 s dalla chiusura del WebSocket -- 0.0 s
PASS Dubbio 2: contatto tolto entro 5 s da una chiusura TCP brusca -- 0.0 s
```

Dopo la chiusura `pjsip show contacts` non elenca più `acme-166.web` e
`GET /ari/endpoints/PJSIP/acme-166.web` dice `offline`. Con la chiusura brusca Asterisk scrive
`WARNING res_http_websocket.c: Web socket closed abruptly` (atteso, nessun effetto).

### Dubbio 5 — `ClientScheme` sulla rotta

- `app.rs::app_router` monta `cti_routes::router` (con `.merge`) dentro il router che il firewall
  `security::http_firewall` avvolge.
- `serve.rs::run` passa `app_router` a `with_client_info`, che aggiunge
  `middleware::from_fn_with_state(config, proxy::client_addr_layer)` **fuori** da tutto: ogni
  richiesta di `/{tenant}/cti/*` ha `ClientAddr` e `ClientScheme` nelle estensioni.
- `client_addr_layer` legge `X-Forwarded-Proto` solo da un proxy in `trusted_proxies`
  (`behind_proxy` fidato con `https` → `ClientScheme::Https`; non fidato → `Http`); sul listener
  TLS (`tls_listener`) sempre `Https`. Un upgrade WebSocket è una `GET` come le altre: stesso
  percorso.
- Nessun cambio di `app.rs`; niente test `cti_routes_see_client_scheme` (serviva solo col
  ripiego). I test del proxy (Task 5) seguono il Ruling P15.

## Avvertenze per i task seguenti

- **Impronta in maiuscolo.** Asterisk scrive `a=fingerprint:SHA-256`. Il §25.1 caso 6 e la f4n
  (Task 6) confrontano l'algoritmo senza distinzione di maiuscole (RFC 8122 lo vuole
  insensibile); il client `f4n-sip.py` manda il suo SDP con `sha-256` minuscolo, accettato.
- **`opaque`** nella sfida: il proxy (Task 5) riscrive solo `response`, il resto
  dell'intestazione resta com'è.
- **`telephone-event`** nell'SDP verso il browser: «solo PCMA/PCMU» si legge come codec audio,
  con il `telephone-event` dei DTMF ammesso.
- **Nessun `REGISTER` di chiusura**: il test `close_unregisters` del Task 5 non serve (Dubbio 2).

## Ricognizione del codice (Step 2)

Ricerche con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`, indice
di develop) e grep sui letterali, su HEAD `866730a`.

### Siti di composizione dell'interno (§9.4, §9.5) — elenco chiuso

In `crates/yggdrasil-telephony/src/`:

| Sito | Dove | Note |
|---|---|---|
| chiamata diretta | `config_gen.rs::extension_exten` (~2554): `Dial(PJSIP/{slug}-{number}{mobile})` (~2595, ~2599) e il ramo con `Set(YGG_DIAL=PJSIP/{slug}-{number})` (~2605) + `contacts_steps` (~2603) + `desk_steps` (~2613) | Ruling P14: `Set(YGG_WEB=…)` prima di `contacts_steps`/`desk_steps` |
| più contatti | `config_gen.rs::contacts_steps` (~2651): `YGG_DIAL=${YGG_DIAL}&PJSIP/{slug}-{number}/${YGG_CU}` e il ripiego `PJSIP/{slug}-{number}` | chiamato da `extension_exten` e `unrecorded_phone_steps` |
| postazione occupata | `config_gen.rs::desk_steps` (~2622) | salta all'etichetta `dial` |
| ring group, follow-me, operatori, segretaria, ritorno dal parcheggio, click-to-call | `config_gen_apps.rs::unrecorded_phone_steps` (~1011: `Set(YGG_DIAL=PJSIP/{slug}-{extension})` ~1025, `PJSIP/{slug}-{extension}{extra}` ~1044), via `phone_steps` (~969) e `guarded_phone_steps` (~987) | chiamanti: `ring_group_dialplan` (~837), `agent_context` (~1633), `follow_me_dialplan` (~1786, ~1801), `config_gen_services.rs::services_dialplan` (ritorno dal parcheggio ~819), `filters_dialplan` (segretaria ~996), `config_gen.rs::command_contexts` (`sys_c2cring` ~2148) |
| destinazione `Extension` di rotte e applicazioni | `config_gen.rs::InboundTargets::steps` (~1970): `dial_step(slug, "PJSIP/{slug}-{number}", "", "")` | solo se l'interno non è «esteso» (altrimenti `Goto(sys_internal)`) |
| hint dell'interno | `config_gen.rs::extension_hint` (~2504, testo ~2514), chiamato da `generate_config_with_ca_root` (~4246) | |
| hint di `sys_agent` | `config_gen_apps.rs::agent_context` (~1666) | Ruling P13 |
| `sys_c2cring` | passa da `unrecorded_phone_steps` (`command_contexts` ~2148): nessun testo proprio | Ruling P13 |

Fuori elenco: `config_gen.rs` ~1439/~1586 compongono trunk (`…@{slug}-{trunk}`);
`config_gen_services.rs` ~473/~1065 sono commenti; paging e citofono
(`yggdrasil-server/src/call_services/paging.rs`) esclusi dal §9.4.

### Parser di canale/endpoint (§10.2, Verifica 1)

`rsplit_once('-')` in `yggdrasil-server/src` e `yggdrasil-ari/src`:

| Riga | Cosa divide | Categoria |
|---|---|---|
| `yggdrasil-ari/src/calls.rs:66` (`tenant_of`), `:76` (`split_endpoint`), `:94` (`endpoint_of`) | canale / endpoint | funzioni di `yggdrasil_ari::calls` |
| `events/calls.rs:118` (`endpoint_of`), `:149` | canale | sito di canale (Task 4) |
| `calls/runner.rs:233` (`pjsip_party`) | canale | sito di canale (Task 4) |
| `cdr/collector.rs:1462`, `:2975` (`endpoint_of`), `:2982` (`identifier`) | canale / endpoint | sito di canale (Task 4) |
| `events/ws.rs:246` | id di connessione | eccezione |
| `cdr/collector.rs:1215` | `PAGE_MEMBER_PREFIX` | eccezione |
| `cdr/collector.rs:3007`, `:3009`, `:3012`, `:3054`, `:3056`, `:3135` | context | eccezione |
| `cdr/writer.rs:468` | context | eccezione |

Chiamanti di `yggdrasil_ari::endpoint_identifier` (trace_path, entrata): `ui_calls::active_calls_list`,
`ui_extensions::calls_by_identifier`, `events::extensions::extension_of`,
`calls::runner::pjsip_party`, `events::resolve::resolve`, `services::registration::states`. A
questi si aggiungono `events/extensions.rs::ExtensionTracker::{set_endpoints, endpoint_changed,
set_calls, refresh}` e `events/pipeline.rs::ExtensionStates::endpoint_changed` (Verifica 1 del
piano). `ui_extensions::calls_by_identifier`, `events::resolve::resolve` e
`services::registration::states` non sono nella Verifica 1: il Task 4 li valuta (la pagina delle
registrazioni mostrerebbe `166.web` come identificatore a sé).

### Legame, scollegamento, cancellazione, rigenerazione

- `yggdrasil_telephony::contacts::personal::link_user` (`contacts/personal.rs` 218-313),
  `purge_one` (345-363), `purge_user_data` (367-369).
- `services::extensions::set_user_link` (`services/extensions.rs` 243-275): legame e
  scollegamento dal servizio; `services::extensions::regenerate_sip_password` (559-572) →
  `yggdrasil_telephony::extension::regenerate_sip_password` (`extension.rs` 583-595).
- `services::users::delete_user` (`services/users.rs` 973-1055) chiama già `set_user_link(None)` e
  `credentials_changed`; `services::personal_contacts::purge_orphans_all` (546-609). Rotazione
  secondo il Ruling P5.
- `extension::generate_sip_password` (`extension.rs` ~384) è `pub(crate)` e dà base64 URL-safe:
  il Task 1 aggiunge `generate_web_password` (Ruling P1).

### Costruzioni letterali di `Extension`

`extension.rs::create_extension_with_caller_id` (~419); test `yggdrasil-telephony/tests/it/
{class_of_service.rs:21, security.rs:507, recording.rs:84}`; le altre (in
`provisioning/model.rs` sono di un tipo diverso) le segnala il compilatore. Tutte prendono
`webrtc: None` nel Task 1.

### Audit

Azioni in `crates/yggdrasil-server/src/services/audit.rs` (costanti `pub const`); nessun elenco
delle azioni per il filtro della pagina «Audit» in `crates/yggdrasil-ui` (il filtro è a testo
libero): `WEBRTC_CONNECT`/`WEBRTC_REFUSED` entrano solo nel catalogo. Soggetti secondo il Ruling P7.

### `ui_cti_overview` e `CtiStateView`

`ui_cti.rs::ui_cti_overview` (409-417) → `services::cti::overview` → `overview_view`, che riempie
`CtiStateView { status, registered, ringing, desk }` da `ExtensionStateData` (`ui_cti.rs` ~321).
`services::cti::own_extension` (`services/cti.rs` 468-487) proietta solo `display_name` e
`user_linked_at` (Ruling P16).

## Ricognizione end-to-end (Step 3)

Grep su `packaging/test/in-container-test.sh` e `packaging/test/sipp/run.sh` del 2026-12-14:

- `215`, `216`, `217`, `5134`, `5135`, `5136`, `f4n`, `/root/f4n-` **mai usati**: i valori del
  piano restano (interni 215 A, 216 B, 217 C; porte 5134-5136).
- La f4m usa 212-214 (`f4m_ext_a=212`, riga ~22882) e 5131-5133 (`f4m_port_a=5131`, ~22885).
- Sezioni: elenco in testa alla riga 19; `e2e_select` con `deps` a riga 517 (`[f4m]=16c`) e
  `known` a 519. La f4n aggiunge `[f4n]=16c` e `f4n` in entrambi (Task 6, Ruling P19).
- Aiuti globali: `check` (498), `wait_for` (625), `ui_request` (1915), `json_get` (2040), `v1`
  (2061), `reload_ok_since` (2149), `ast_cli` (3592).
- f4m (da ~22848): ruoli con `POST /api/v1/roles` e utenti con `POST /api/v1/users` attraverso
  `f4m_api`/`f4m_user` (~23022, ~23322-23327); login con `f4m_login` (`/api/tenant_login`, 303 →
  `session_cookie`) e cambio password con `f4m_pw_body` (`POST /api/v1/me/password`); cookie in
  `/root/f4m-cookie-<utente>` (600) con `f4m_keep_cookie`; server function con `f4m_fn`
  (`POST $ui_base/api/<fn>` col cookie e l'`Origin`), `f4m_ov_is`/`f4m_fn_is` per `wait_for`;
  telefoni `vmphone.py` avviati con `sipp_relay tel pystart "f4m-<n>" vmphone.py …` (~23308) e
  comandati con `f4m_ctl` (`sipp_relay <box> ctl <nome> <seq> …`); pulizia `f4m_restore` (~23260).
- Audit: `mongo_rec prov-registri` e `cp "$rec_relay_file" "$f4m_tmp/audit.txt"` (~23699), poi
  `f4m_audit <azione> <attore> <soggetto>` (~23154).
- WebSocket: `/root/f4m-ws.py` copiato dal testo di `/root/f4c-ws.py` (~23080), avviato con
  `f4m_ws_start` (~23082); la f4n segue lo stesso schema per il WebSocket v1 degli eventi.

Nessun valore diverso dal piano: Valori e §25 della spec invariati.

## Contratti comuni (Step 4-7)

- `yggdrasil_ari::calls`: `WEB_DEVICE_SUFFIX = ".web"`, `Device { Phone, Browser }`, `device_of`,
  `web_endpoint`, riesportati da `yggdrasil_ari` (Ruling P2); `AriClient::sip_ws_url`
  (`http://H:P/ari` → `ws://H:P/ws`, `https` → `wss`).
- `yggdrasil_telephony::extension`: `Extension.webrtc: Option<WebRtcDevice>` (assente = spento,
  non scritto se `None`, oscurato nel `Debug`), `WebRtcDevice` con `Debug` `password: "***"`,
  `web_allowed`, `web_active`, `WEBRTC_NOT_ALLOWED`, `generate_web_password` (Ruling P1);
  `yggdrasil-telephony` dipende da `yggdrasil-ari` (Ruling P2: il `Cargo.lock` cambia solo la
  lista delle dipendenze; cargo avvisa «unused dependency» finché il Task 3 non la usa).
- `yggdrasil-server`: modulo `webrtc` con la `PanelRoute` `GET /{tenant}/cti/sip`, limiti, testi e
  codici di chiusura; gestore provvisorio montato da `cti_routes::router` (`.merge`) che fa i
  controlli d'accesso dei punti 1-5 e risponde 503 «Servizio non disponibile.»;
  `cti_routes::{authorize, Access, refuse}` `pub(crate)`; `audit::{WEBRTC_CONNECT,
  WEBRTC_REFUSED}`; `tests/it/{webrtc_proxy,extensions_webrtc}.rs` vuoti e registrati.
- Conteggi aggiornati: `cti_routes::tests::panel_routes_declared` (tre rotte sotto
  `/{tenant}/cti/`), `api_v1_inventory::every_panel_route_exists_and_refuses_bearer` (la rotta
  con cookie 503, con Bearer 401).

Note datate nella spec: §8.1 (Ruling P1) e §25.1 caso 6 (impronta in maiuscolo).
