# Chiamate base end-to-end (Fase 1, pezzo 1) — piano di implementazione

> **Chiuso.** Pezzo completato e unito in `develop` (vedi `docs/progress/JOURNAL.md`); le caselle sono state spuntate a posteriori il 2026-12-08, perché all'epoca il piano non si spuntava.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** chiamate reali fra interni e verso/da trunk, con rotte, reload senza interruzioni e
chiamate attive via ARI, provate con SIPp contro l'Asterisk installato.

**Architecture:** il percorso delle chiamate è il dialplan generato da
`yggdrasil-telephony::config_gen` (nuovi context di rotta per tenant); il supervisor ricarica i
moduli via ARI invece di riavviare Asterisk; un client degli eventi ARI (WebSocket) mantiene le
chiamate attive in un canale `watch` letto dalle API.

**Tech Stack:** Rust 2024, Axum 0.8, MongoDB 3.9 (driver), Asterisk 22 (PJSIP + ARI),
`tokio-tungstenite` (già nel `Cargo.lock` tramite axum), SIPp (`sip-tester` Debian) solo nel
container di test.

**Spec:** `docs/superpowers/specs/2026-10-17-phase1-calls-design.md`

## Global Constraints

- Nessun `unwrap`/`expect`/`panic!` nei `src/` di produzione.
- Comando della suite invariato: `cargo test --workspace -- --test-threads=1`; più
  `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings`.
- Output dei comandi su file seguito da `echo EXIT_CODE=$?`, niente pipe nei comandi cargo;
  log in `<workspace SDD>/logs/`.
- Ricerche strutturali con `codebase-memory-mcp` prima di `grep` (il grafo indicizza il
  repository principale, non il worktree: per il codice nuovo `grep`/Read nel worktree).
- Nulla installato sull'host (niente `sudo`, gestori di pacchetti, `cargo install`): SIPp,
  build di Asterisk e test di installazione solo in container Docker. Container preesistenti
  `sad_carson`, `gifted_moore`, `eloquent_yalow` da non toccare. Docker pulito a fine task.
- Chiave privata `~/.config/yggdrasil-dev/asterisk-signing.priv`: mai leggerla, stamparla o
  copiarla; solo passarne il percorso (`YGGDRASIL_SIGNING_KEY`).
- Nessun push, tag, remote; commit in italiano con prefisso `feat:`/`fix:`/`test:`/`docs:`,
  **nessun trailer Co-Authored-By né riferimento AI**.
- Versioni di dipendenze nuove verificate con `cargo info`/`cargo search` e riportate nel
  report; nessuna dipendenza fuori da kickoff §2.
- Messaggi verso l'utente in italiano; dettagli interni (URI, errori del driver) solo nel log.
- Nomi: moduli RBAC `Routes` e `ActiveCalls`; collezioni `outbound_routes`, `inbound_routes`;
  context `tenant-{slug}`, `tenant-{slug}-out-{n}`, `from-trunk-{slug}-{trunk}`.
- Codec `alaw,ulaw` (in quest'ordine); trasporti UDP e TCP su `0.0.0.0:5060`.
- Moduli ricaricati, in ordine: `res_pjsip.so`, `pbx_config.so`, `app_queue.so`.

## Ruling di pianificazione (scostamenti dalla spec)

- Le API REST esistenti stanno sotto `/{tenant}/extensions`, `/{tenant}/trunks`, senza `/api`
  (che è il prefisso delle server function Leptos con controllo d'origine). Per coerenza le
  chiamate attive sono `GET /{tenant}/calls/active` e `GET /platform/calls/active` (la spec
  diceva `/{tenant}/api/calls/active`), le rotte `/{tenant}/outbound-routes` e
  `/{tenant}/inbound-routes`. `calls`, `outbound-routes`, `inbound-routes` entrano in
  `RESERVED_TENANT_SLUGS` (gli slug ammettono `-`).
- Le migrazioni dei tenant diventano due insiemi (`yggdrasil-acl` e `yggdrasil-telephony`):
  `provision_tenant` riceve `tenant_migrations: &[&MigrationSet]` e `migrate_tenants` applica
  entrambi.

## Review Focus

1. Trunk `ip` con `host` che è un nome DNS e non un IP: `identify`/`match` accetta anche nomi;
   la generazione deve scriverlo senza rifiutarlo (test in Task 2).
2. Pattern di rotta che si sovrappongono fra due rotte (`_0X.` e `_00X.`): vince la priorità
   più bassa (prima inclusa), non la più specifica (test in Task 2).
3. Cancellazione di un trunk o di una destinazione mentre una rotta li usa: 409, nessuna
   configurazione rotta generata (test in Task 1 e Task 3).
4. ARI che cade e torna durante una chiamata: le chiamate attive passano a "non disponibili"
   e dopo la riconnessione tornano coerenti con `GET /ari/channels` (test in Task 5).
5. Raffica di modifiche CRUD: un solo giro di reload per raffica, nessun riavvio (test in
   Task 4).

---

### Task 1: Modello delle rotte e campi nuovi di interni e trunk

**Files:**
- Create: `crates/yggdrasil-telephony/src/route.rs`, `crates/yggdrasil-telephony/src/migrations.rs`
- Modify: `crates/yggdrasil-telephony/src/{lib.rs,extension.rs,trunk.rs,queue.rs,validation.rs,error.rs}`,
  `crates/yggdrasil-db/src/tenant.rs` (`provision_tenant`), chiamanti di `provision_tenant`,
  `crates/yggdrasil-server/src/tenant_migrations.rs`
- Test: `crates/yggdrasil-telephony/tests/route.rs`, `tests/{extension,trunk,queue}.rs`,
  `crates/yggdrasil-server/tests/tenant_migrations_startup.rs`

**Interfaces:**
- Produces:
  - `Extension.outbound_caller_id: Option<String>` (`#[serde(default)]`), validato con
    `validate_caller_id` (solo `0-9 +`, 1-20 caratteri).
  - `enum TrunkAuthMode { Registration, Ip }` (serde `snake_case`, default `Registration`);
    `Trunk.auth_mode: TrunkAuthMode`, `Trunk.caller_id: Option<String>`. Con `Ip` username e
    password sono stringhe vuote e non sono richieste.
  - `route.rs`: `OUTBOUND_ROUTES_COLLECTION = "outbound_routes"`,
    `INBOUND_ROUTES_COLLECTION = "inbound_routes"`;
    `struct OutboundRoute { name (_id), priority: u32, pattern, strip: u8, prepend, trunk, caller_id: Option<String>, created_at }`;
    `enum DestinationKind { Extension, Queue }`; `struct Destination { kind, number }`;
    `struct InboundRoute { name (_id), trunk, did, destination: Destination, created_at }`;
    CRUD `create_/find_/list_/update_/delete_outbound_route` e `..._inbound_route` con firme
    analoghe a `trunk.rs` (`db: &Database`); `list_outbound_routes` ordinato per `priority`.
  - Validatori in `validation.rs`: `validate_pattern` (numero `0-9*#+` oppure `_` seguito da
    `0-9 X Z N . ! [ ] -`, 1-40 caratteri), `validate_prepend` (`0-9 + * #`, 0-20),
    `validate_did` (`any` oppure `+?[0-9]{1,20}`), `validate_caller_id`.
  - `TelephonyError::{InvalidValue(String), Conflict(String), NotFound(String)}` se mancano
    (riusare i varianti esistenti dove già coprono il caso).
  - Integrità: `create_*_route` rifiuta trunk o destinazione inesistenti (`NotFound`);
    `priority` duplicata → `AlreadyExists` (indice unico); `(trunk, did)` duplicato →
    `AlreadyExists`; `delete_trunk` con rotte che lo usano → `Conflict`; `delete_extension`/
    `delete_queue` usati da una rotta in entrata → `Conflict`.
  - `migrations.rs`: `pub const TELEPHONY_MIGRATIONS: MigrationSet` (owner
    `"yggdrasil-telephony"`), v1: indici unici `outbound_routes.priority`,
    `inbound_routes.{trunk,did}` e `$set auth_mode: "registration"` sui trunk senza campo;
    `down` toglie indici e campo.
  - `provision_tenant(ctx, slug, display_name, control_migrations, tenant_migrations: &[&MigrationSet])`;
    `migrate_tenants` applica `[&yggdrasil_acl::SEED_MIGRATIONS, &yggdrasil_telephony::TELEPHONY_MIGRATIONS]`.

- [x] **Step 1: test che falliscono** in `tests/route.rs`: `outbound_routes_are_listed_by_priority`,
  `duplicate_priority_is_rejected`, `route_with_missing_trunk_is_not_found`,
  `inbound_route_with_missing_destination_is_not_found`, `duplicate_trunk_did_is_rejected`,
  `injection_characters_are_rejected` (pattern `_0X.\n[evil]`, prepend `1;x`, DID `1,2`);
  in `trunk.rs`: `ip_trunk_needs_no_credentials`, `trunk_used_by_route_cannot_be_deleted`,
  `legacy_trunk_without_auth_mode_reads_as_registration` (documento inserito senza campo);
  in `extension.rs`/`queue.rs`: `destination_of_inbound_route_cannot_be_deleted`;
  in `tenant_migrations_startup.rs`: tenant con trunk legacy → dopo `migrate_tenants` ha
  `auth_mode: "registration"` e gli indici esistono; secondo giro idempotente.
- [x] **Step 2:** eseguire i test, attesi rossi (simboli mancanti).
- [x] **Step 3:** implementare tipi, validatori, CRUD, integrità, migrazioni e la nuova firma
  di `provision_tenant` (aggiornare tutti i chiamanti trovati con codebase-memory).
- [x] **Step 4:** test del crate e del server verdi; suite completa verde.
- [x] **Step 5: commit** `feat: rotte in uscita e in entrata, trunk con autenticazione per IP, CallerID (Fase 1, pezzo 1)`.

### Task 2: Configurazione generata per chiamate reali

**Files:**
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs`
- Test: `crates/yggdrasil-telephony/tests/config_gen.rs`

**Interfaces:**
- Consumes: Task 1 (tipi e `list_*`).
- Produces: `generate_config(mongo, config_dir)` invariata nella firma; contenuto dei file
  come da spec, sezione "Configurazione generata".

- [x] **Step 1: test che falliscono** (asserzioni sul testo dei file generati):
  - `pjsip_has_global_identifier_order_and_tcp_transport`: contiene `[global]`,
    `endpoint_identifier_order = ip,username`, `[transport-udp]` e `[transport-tcp]` su
    `0.0.0.0:5060`; nessuna sezione `type = endpoint` chiamata `anonymous`.
  - `extensions_allow_alaw_then_ulaw`: ogni endpoint ha `allow = alaw,ulaw`.
  - `outbound_routes_are_included_in_priority_order`: rotte con priorità 20 (`_0X.`) e 10
    (`_00X.`) → in `[tenant-acme]` la riga `include => tenant-acme-out-10` precede
    `include => tenant-acme-out-20`.
  - `outbound_dial_applies_strip_and_prepend`: rotta `_0X.`, strip 1, prepend `+39`, trunk
    `prov` → `Dial(PJSIP/+39${EXTEN:1}@acme-prov)`.
  - `caller_id_precedence`: interno con `outbound_caller_id` → `Set(CALLERID(num)=...)` usa
    `${...}` per interno (variabile di canale impostata dall'endpoint) oppure, in assenza, il
    `caller_id` della rotta, poi del trunk. Scelta implementativa: impostare sull'endpoint
    dell'interno `set_var = YGG_OUT_CID=<numero>` e nel context di rotta
    `Set(CALLERID(num)=${IF($["${YGG_OUT_CID}"!=""]?${YGG_OUT_CID}:<rotta-o-trunk>)})`; il test
    verifica le tre combinazioni.
  - `ip_trunk_has_identify_and_no_registration`: trunk `ip` con host `203.0.113.5` → sezione
    `type = identify`, `match = 203.0.113.5`, `endpoint = acme-prov`; nessuna
    `type = registration`; trunk con host `sip.provider.example` → `match = sip.provider.example`.
  - `registration_trunk_also_has_identify`.
  - `inbound_routes_generate_from_trunk_context`: DID `0612345678` → interno 100;
    `any` → coda 600; esistono `[from-trunk-acme-prov]`, `exten => 0612345678,1,Dial(PJSIP/acme-100)`,
    il ramo `any` dopo gli esatti, e il ramo finale per DID senza rotta con `Log(NOTICE,` e `Hangup(1)`.
  - `tenants_never_include_each_other`: due tenant con le stesse rotte → nessun `include`
    di `tenant-beta` dentro un context di `acme` e viceversa.
- [x] **Step 2:** rossi.
- [x] **Step 3:** estendere `generate_config` (una funzione privata per sezione; nessun
  valore scritto senza i validatori del Task 1).
- [x] **Step 4:** verdi; suite completa verde.
- [x] **Step 5: commit** `feat: configurazione PJSIP e dialplan per rotte, trunk per IP, alaw e TCP`.

### Task 3: API delle rotte, moduli RBAC `Routes` e `ActiveCalls`

**Files:**
- Create: `crates/yggdrasil-server/src/call_routes.rs` (non `routes.rs`, per non confondersi
  con le route HTTP)
- Modify: `crates/yggdrasil-acl/src/{module.rs,seed.rs}`, `crates/yggdrasil-db/src/slug.rs`,
  `crates/yggdrasil-server/src/{lib.rs,main.rs,extensions.rs,trunks.rs,queues.rs}`
- Test: `crates/yggdrasil-server/tests/call_routes.rs`, test esistenti di slug e seed

**Interfaces:**
- Consumes: Task 1.
- Produces: `Module::{Routes, ActiveCalls}`; seed ACL v3 (`tenant-admin`: `Routes: Scrittura`,
  `ActiveCalls: Lettura`; `privacy-admin`: `Nessuno` per entrambi; `down` con `$pull` da tutti
  i ruoli, come la v2); `call_routes::router(state: AppState) -> Router` montato come
  `trunks::router`; endpoint `GET/POST /{t}/outbound-routes`, `GET/PUT/DELETE /{t}/outbound-routes/{name}`,
  idem `inbound-routes`, con `Elenco`/`Lettura`/`Scrittura` come i trunk; ogni scrittura chiama
  `regenerate_and_reload`. Errori: `InvalidValue` → 422, `NotFound` di riferimento → 422,
  `AlreadyExists` → 409, `Conflict` → 409; i `DELETE` di trunk, interni e code mappano
  `Conflict` → 409.

- [x] **Step 1: test che falliscono** in `tests/call_routes.rs` (stesso stile di
  `tests/trunks.rs`): CRUD completo 201/200/204; 422 per pattern non valido e trunk
  inesistente; 409 per priorità duplicata e per cancellazione di un trunk usato; 403 per
  utente con `Routes: Elenco` che tenta `POST`; 401 senza sessione; dopo una creazione
  `pjsip.conf`/`extensions.conf` nella directory di configurazione contengono la rotta e
  `asterisk_reload` è stato notificato. Test seed: dopo la v3 `tenant-admin` ha le due grant,
  `down` le toglie. Test slug: `calls`, `outbound-routes`, `inbound-routes` riservati.
- [x] **Step 2:** rossi.
- [x] **Step 3:** implementare; aggiungere le nuove route al test d'inventario "nessuna route
  nuda" se ne esiste uno per le API REST (cercarlo con codebase-memory: `RequiredPermission`).
- [x] **Step 4:** verdi; suite completa verde.
- [x] **Step 5: commit** `feat: API delle rotte e moduli RBAC Routes e ActiveCalls`.

### Task 4: Reload dei moduli via ARI, senza riavvio

**Files:**
- Modify: `crates/yggdrasil-ari/src/client.rs`, `crates/yggdrasil-asterisk-supervisor/src/{supervisor.rs,status.rs}`,
  `crates/yggdrasil-asterisk-supervisor/src/bin/fake_asterisk.rs`
- Test: `crates/yggdrasil-asterisk-supervisor/tests/` (file esistente del ciclo di vita o
  nuovo `reload.rs`), test di `client.rs`

**Interfaces:**
- Produces: `AriClient::reload_module(&self, module: &str) -> Result<(), AriError>`
  (`PUT {base}/asterisk/modules/{module}`, 204 → `Ok`, 401 → `Unauthorized`, 404 →
  `UnexpectedStatus(404)`); `AsteriskStatus.reloads: u32` e
  `AsteriskStatus.last_reload: Option<ReloadOutcome>` con
  `struct ReloadOutcome { at_unix: i64, ok: bool }` (serde, campi `#[serde(default)]`).
  Il ramo `reload.notified()` del supervisor: drena le notifiche arrivate entro 500 ms,
  chiama `reload_module` per `res_pjsip.so`, `pbx_config.so`, `app_queue.so`; se tutte `Ok`
  pubblica `last_reload ok` e **non** riavvia; altrimenti `warn` e riavvio come oggi.
  `fake_asterisk`: registra in `.fake_asterisk_reloads` una riga per ogni `PUT` ricevuto;
  se esiste `.fake_asterisk_reload_fails` risponde 500.
  Nota per la UI: aggiornare i tipi speculari in `yggdrasil-ui` se esistono
  (`ui_status.rs`/conversione) senza cambiare la dashboard oltre a non rompersi.

- [x] **Step 1: test che falliscono**: `reload_uses_ari_and_does_not_restart` (dopo una
  notifica `.fake_asterisk_reloads` ha 3 righe nell'ordine atteso, `.fake_asterisk_starts`
  ne ha 1, `last_reload.ok == true`); `burst_of_notifications_reloads_once` (10 notifiche in
  100 ms → 3 righe); `failed_reload_falls_back_to_restart` (con il marker → 2 avvii,
  `last_reload.ok == false`); test di `reload_module` contro un server axum di prova (204,
  401, 500).
- [x] **Step 2:** rossi.
- [x] **Step 3:** implementare.
- [x] **Step 4:** verdi (anche 5 ripetizioni dei test del supervisor, per la stabilità);
  suite completa verde.
- [x] **Step 5: commit** `feat: reload della configurazione via ARI senza riavviare Asterisk`.

### Task 5: Client degli eventi ARI e modello delle chiamate attive

**Files:**
- Create: `crates/yggdrasil-ari/src/events.rs`, `crates/yggdrasil-ari/src/calls.rs`
- Modify: `crates/yggdrasil-ari/{Cargo.toml,src/lib.rs,src/client.rs}`, `Cargo.toml` del
  workspace (`tokio-tungstenite`, stessa versione già nel `Cargo.lock`, verificata con
  `cargo tree -i tokio-tungstenite`)
- Test: `crates/yggdrasil-ari/tests/events.rs`

**Interfaces:**
- Produces:
  - `AriClient::channels(&self) -> Result<Vec<AriChannel>, AriError>` (`GET /channels`).
  - `struct AriChannel { id, name, state, caller: CallerId, connected: CallerId, dialplan: Option<DialplanCep>, creationtime }`
    (solo i campi usati, `#[serde(default)]` dove opzionali).
  - `calls.rs`: `struct ActiveCall { channel_id: String, tenant: Option<String>, endpoint: String, caller: String, connected: String, state: String, since_unix: i64 }`;
    `enum ActiveCalls { Unavailable, Known(Vec<ActiveCall>) }` (serde);
    `fn tenant_of(channel_name: &str, known_tenants: &[String]) -> Option<String>`: da
    `PJSIP/{slug}-{resto}-{id}` sceglie lo slug noto più lungo che è prefisso seguito da `-`
    (gli slug contengono `-`).
  - `events.rs`: `pub async fn run_events(client: AriClient, ws_url: String, app: &str, tenants: impl Fn() -> Vec<String>, tx: watch::Sender<ActiveCalls>, shutdown: impl Future<Output=()>)`:
    connette `ws_url` = `ws://127.0.0.1:{porta}/ari/events?app=yggdrasil&subscribeAll=true`
    con basic auth nell'header; a connessione aperta legge `channels()` e pubblica
    `Known(..)`; applica `ChannelCreated`/`ChannelStateChange`/`ChannelConnectedLine`/
    `ChannelDestroyed`; a disconnessione pubblica `Unavailable` e riprova con backoff
    (1 s, ×2, massimo 30 s); termina su `shutdown`.
- [x] **Step 1: test che falliscono** con un server axum di prova che espone `/ari/channels`
  e un WebSocket `/ari/events`: `snapshot_then_events_build_state`;
  `destroyed_channel_disappears`; `disconnect_publishes_unavailable_then_resyncs` (il server
  chiude il WS, poi lo riapre con un elenco di canali diverso → stato uguale al nuovo
  elenco); `wrong_credentials_keep_unavailable`; unit test di `tenant_of` con slug `a-b` e
  `a` entrambi noti e canale `PJSIP/a-b-100-0001` → `a-b`.
- [x] **Step 2:** rossi.
- [x] **Step 3:** implementare.
- [x] **Step 4:** verdi; suite completa verde.
- [x] **Step 5: commit** `feat: eventi ARI e chiamate attive`.

### Task 6: Chiamate attive nel server

**Files:**
- Modify: `crates/yggdrasil-server/src/{tenant.rs (AppState),lifecycle.rs,main.rs,lib.rs}`,
  nuovo `crates/yggdrasil-server/src/active_calls.rs`; costruttori di `AppState` nei test
  (aggiungere il campo)
- Test: `crates/yggdrasil-server/tests/active_calls.rs`

**Interfaces:**
- Consumes: Task 3 (`Module::ActiveCalls`), Task 5 (`ActiveCalls`, `run_events`).
- Produces: `AppState.active_calls: watch::Receiver<yggdrasil_ari::ActiveCalls>`;
  `run_with_asterisk` avvia `run_events` accanto al supervisor con le credenziali ARI di
  `platform_config` e lo stesso token di arresto (un errore degli eventi non ferma il
  servizio: solo log); `active_calls::router(state) -> Router` con
  `GET /{t}/calls/active` (`RequiredPermission { ActiveCalls, Elenco }`, solo canali con
  `tenant == Some(t)`) e `GET /platform/calls/active` (sessione di piattaforma, tutti i
  canali). Risposta JSON `{"available": bool, "calls": [...]}`; `Unavailable` →
  `available: false`, `calls: []`.
- [x] **Step 1: test che falliscono**: un tenant vede solo i propri canali (canali di `acme`,
  `beta` e senza tenant nel `watch`); utente senza `ActiveCalls` → 403; senza sessione → 401;
  piattaforma vede tutto; `Unavailable` → `available: false`.
- [x] **Step 2:** rossi.
- [x] **Step 3:** implementare.
- [x] **Step 4:** verdi; suite completa verde.
- [x] **Step 5: commit** `feat: API delle chiamate attive per tenant e piattaforma`.

### Task 7: Asterisk con i moduli necessari, test end-to-end con SIPp, documenti

**Files:**
- Modify: `asterisk-build/container-build.sh` (`REQUIRED_MODULES`), `asterisk-build/versions.env`
  se cambia qualcosa, `packaging/install-test.sh`, `packaging/test/in-container-test.sh`,
  nuovo `packaging/test/sipp/` (scenari XML), `packaging/README.md`, `docs/roadmap.md`,
  `docs/progress/{STATE,JOURNAL}.md`, la spec (riga di stato e "Scostamenti decisi in
  esecuzione" da tutti i `Ruling:` del ledger)
- Test: il test di installazione

**Interfaces:**
- Consumes: tutti i task precedenti.

- [x] **Step 1:** verificare nel tarball esistente (`asterisk-build/dist/`, quello autonomo
  da 133346287 B) la presenza di `res_pjsip_endpoint_identifier_ip.so`, `codec_alaw.so`,
  `codec_ulaw.so`, `res_pjsip_transport_websocket` non serve; TCP è in `res_pjsip`. Se manca
  un modulo: aggiungerlo a `REQUIRED_MODULES` e ricostruire con `asterisk-build/build.sh`
  (container, rete verso downloads.asterisk.org e apt). Riportare l'elenco dei moduli nel
  report.
- [x] **Step 2:** immagine SIPp di test: `debian:12` + `apt-get install sip-tester` con
  versione fissata (ricavata con `apt-cache policy sip-tester` nel container e scritta in
  `packaging/test/sipp/Dockerfile`), costruita e rimossa da `install-test.sh`; il container
  SIPp sta sulla rete Docker del test.
- [x] **Step 3:** nuova sezione del test di installazione (dopo la 16b), con il canale `/relay`
  o le API per creare: tenant `acme` (già dal wizard) con interni 100 e 101, trunk `prov` di
  tipo `ip` con host = IP del container SIPp provider, rotta in uscita `_0X.` strip 1 prepend
  `39`, rotta in entrata DID `0612345678` → 100; tenant `beta` con interno 100. Verifiche,
  ciascuna con `check`:
  1. registrazione di 100 e 101 (SIPp `REGISTER` con le credenziali restituite dalla
     creazione) → 200;
  2. 100 chiama 101 (SIPp UAC verso Asterisk, SIPp UAS registrato come 101 risponde): durante
     la chiamata `GET /acme/calls/active` ha 2 canali `available: true`; dopo il BYE 0;
  3. durante una chiamata di 20 s, `PUT` di un interno: la chiamata termina con il BYE
     previsto dallo scenario (nessun errore SIPp), il PID di Asterisk è invariato e
     `restarts` (dashboard di piattaforma) non aumenta;
  4. 100 chiama `0123456` → il provider SIPp UAS riceve `INVITE sip:39123456@...` (scenario
     con verifica della Request-URI) e il CallerID atteso;
  5. il provider SIPp UAC chiama `0612345678` → l'UAS registrato come 100 risponde;
  6. `beta-100` chiama `101` → nessun interno di `acme` squilla (risposta 404 o chiusura
     senza 200);
  7. `INVITE` senza autenticazione da un IP non di trunk → 401 o 403.
- [x] **Step 4:** `build-release.sh` completo (`YGGDRASIL_SIGNING_KEY` = percorso della
  chiave di sviluppo) e matrice ridotta: debian-12 e alpine-3.22, modalità explicit e
  rendered, una dopo l'altra, senza cargo in parallelo sull'host
  (`YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub`).
- [x] **Step 5:** documenti: README di packaging (SIP 5060 UDP/TCP da aprire, trunk per IP,
  reload via ARI), roadmap (Fase 1: pezzo 1 completato sul branch, merge in attesa), STATE e
  JOURNAL (merge non eseguito), spec con stato e scostamenti.
- [x] **Step 6:** suite, fmt, clippy, shellcheck (in container se non c'è sull'host) verdi;
  Docker pulito.
- [x] **Step 7: commit** `test: chiamate end-to-end con SIPp contro l'Asterisk installato, documenti (Fase 1, pezzo 1)`.
