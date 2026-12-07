# TFTP integrato e Plug-and-Play (Fase 3, pezzo 5) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** server TFTP nel binario, in sola lettura, spento di default, su UDP 6969 (la 69 con un reindirizzamento documentato), che risponde solo alle reti fidate, solo con il token nel percorso e mai con una configurazione cifrata, servendo gli stessi file di `/_prov/`; Plug-and-Play SIP multicast (SUBSCRIBE `ua-profile` su 224.0.1.75:5060, accanto ad Asterisk) che dalle reti fidate risponde con l'URL HTTPS del tenant associato dalla piattaforma alla rete; guida DHCP (66, 160, 43); controllo 17 di `check-security`; REST, web, TUI e audit; prova end-to-end 16s.

**Architecture:**
- **Dominio** in `crates/yggdrasil-telephony/src/provisioning/`: file nuovi `lan.rs` (`platform_config/tftp` e `platform_config/pnp`, associazioni rete → tenant, validazioni), `pnp.rs` (lettura del SUBSCRIBE, 200 e NOTIFY, URL per produttore, funzioni pure), `dhcp.rs` (guida DHCP, funzione pura); `catalog.rs` (`FetchScheme::Tftp`), `model.rs` (`RefusedReason::SecureConfigOverTftp`); `migrations.rs` (17).
- **Server** in `crates/yggdrasil-server/src/`: `provisioning/fetch.rs` nuovo (la `decide` di `http.rs` spostata e resa indipendente dal canale con `Channel::{Https, Http, Tftp}`); modulo nuovo `lan/` (`mod.rs` con `LanShared` e il task che apre e chiude i listener, `tftp_proto.rs` parser e macchina a stati pure, `tftp.rs` listener e trasferimenti, `pnp.rs` listener, `ifaces.rs` indirizzi locali e gruppi, `rest.rs` di piattaforma); `services/lan_provisioning.rs`; `security/check.rs` (controllo 17); `services/phones.rs` e `provisioning/rest.rs` (vista del tenant).
- **UI e TUI** sul modello dei pezzi precedenti: testi in `crates/yggdrasil-ui/src/phones.rs`.

**Tech Stack:** Rust (Axum 0.8, tokio `UdpSocket`, `socket2` 0.6 come nuova dipendenza diretta del server, `libc` per `getifaddrs` e `IP_MULTICAST_ALL`, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), Asterisk 22.11 (`res_pjsip` su `0.0.0.0:5060`), `insta`, `tftp-hpa`, busybox, `curl`, python3 e nftables nei container della prova.

**Spec:** `docs/superpowers/specs/2026-12-07-phase3-tftp-pnp-design.md` (autorità). Se l'esecutore la sposta, aggiorna questo riferimento nello stesso commit.

## Global Constraints

- **Git**
  - Branch `feat/phase3-tftp-pnp` da `develop` (`794d0bf`); spec e piano sono i primi commit. Prima del Task 2 il branch si riallinea su `develop` con il pezzo 4 unito (spec §20): senza il pezzo 4 in `develop` il Task 2 non parte.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON come nella spec (`tftp`, `pnp`, `secure_config_over_tftp`, `rete_non_fidata`, `tenant_assente`, `tenant_sospeso`, `provisioning_spento`, `url_non_https`). I testi degli ERROR TFTP restano in inglese ASCII (li legge il firmware).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!`/`todo!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings` puliti, in due chiamate separate.
- **Test**
  - Sempre `timeout -s KILL 900` davanti a cargo; un solo comando cargo per chiamata, mai due nello stesso comando.
  - Mai `cargo test` in background. Mai `cargo test` sull'intera workspace o su tutti i test del server: un crate con `-p <crate> --lib` o un file di test con `--test <nome>`, uno alla volta.
  - Ogni comando cargo con `TMPDIR=$PWD/target/tmp`. Ogni suite con MongoDB (testcontainers) sotto lucchetto e con 4 thread, una alla volta, per esempio:
    `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test <nome>`
  - Zero container testcontainers rimasti a fine task (`docker ps --filter label=org.testcontainers=true -q` vuoto). Negli agenti in parallelo nessun test con testcontainers nello stesso momento: chi arriva dopo aspetta il lucchetto.
  - Non toccare container, processi o cartelle `duskterm-*` né `yggdrasil-demo*`. Mai `pkill -f`: fermare per PID.
  - Worktree con il proprio `target/` (il lucchetto resta nel `target/tmp` del worktree principale, percorso assoluto): mai `CARGO_TARGET_DIR` condiviso fra checkout. Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
  - I test con socket UDP veri si legano solo a `127.0.0.1` con porta 0 (mai 69, 5060, 6969 fisse, mai un gruppo multicast vero): due agenti in parallelo non si contendono porte.
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC e `install.sh` non cambiano. Se il Task 1 trova che TFTP o PnP richiedono una capability, o che il PnP non può convivere con Asterisk su 5060 senza cambiare il bind di Asterisk, ci si ferma e si chiede.
- **Segreti:**
  - Token di provisioning e password SIP mai in log, audit, eventi di sicurezza, registro PnP in memoria, risposte REST ai non autorizzati, HTML né backup oltre quanto già previsto dal pezzo 1.
  - Percorso TFTP nei log sempre come `masked_path` (`***/<file>`); l'URL del NOTIFY mai nei log; test con il log catturato nei Task 3 e 4.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI nel crate `yggdrasil-ui`; ogni messaggio che arriva al browser in `MANAGE_MESSAGES` (`crates/yggdrasil-ui/src/server/manage.rs`). Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Compatibilità:** con TFTP e PnP spenti nessun socket nuovo si apre e la rotta `/_prov/` risponde byte per byte come oggi. Le suite esistenti `provisioning_http`, `phones_api`, `public_routes` e gli snapshot `insta` esistenti (`crates/yggdrasil-telephony/tests/snapshots/*.snap`) non cambiano in nessun task: un `.snap` esistente modificato o un'asserzione esistente riscritta è un errore, non un aggiornamento da accettare.
- **Valori**

  | Voce | Valore |
  |---|---|
  | TFTP | UDP `0.0.0.0:<port>`, `port` predefinita 6969, da 1024 a 65535, mai 5060 né 5061; solo RRQ; WRQ → ERROR 2 |
  | ingresso TFTP e PnP | solo `Verdict::Trusted` da zona fidata o loopback (`implicit_trusted` vuoto); altrimenti nessuna risposta |
  | percorso TFTP | `<token>/<file>`, `/` iniziale tolto; `is_valid_token` e `is_valid_file_name` del pezzo 1 |
  | opzioni TFTP | `blksize` 8-65464 risposta `min(x, 1428)`; `tsize`; `timeout` 1-10 s; altre ignorate; `netascii` come `octet` |
  | trasferimenti | 64 in tutto, 4 per IP; timeout predefinito 2 s, 5 ritrasmissioni; 30 minuti al massimo; rollover del blocco a 0; file non firmware al massimo 1 MiB |
  | risposte TFTP | `Refuse` → ERROR 1 «File not found»; `SecureRefused` e WRQ → ERROR 2 «Access violation»; `Busy`/pieno → ERROR 0 «Server busy, retry»; modo non ammesso → ERROR 0 «Unsupported mode»; errore interno → ERROR 0 «Server error»; TID sbagliato → ERROR 5 «Unknown transfer ID» |
  | PnP | socket su `224.0.1.75:5060` con `SO_REUSEADDR`, `SO_REUSEPORT`, `IP_MULTICAST_ALL = 0`; gruppo sulle interfacce IPv4 dentro le reti fidate, ricalcolo ogni 60 s; invio da un socket effimero |
  | limiti PnP | SUBSCRIBE al massimo 4096 byte; 1 risposta per MAC ogni 30 s, 10/minuto per IP, 120/minuto in tutto; ritrasmissione dello stesso `Call-ID`/`CSeq` entro 32 s → solo il 200; NOTIFY ritrasmesso a 1, 2, 4 s; registro in memoria delle ultime 100 |
  | documenti nuovi | controllo `platform_config/_id: "tftp"` (`enabled`, `port`, `updated_at`, `updated_by`) e `_id: "pnp"` (`enabled`, `mappings` al massimo 50 `{network, tenant}`, `updated_at`, `updated_by`) |
  | campi nuovi | `FetchScheme::Tftp` (`"tftp"`), `RefusedReason::SecureConfigOverTftp` (`"secure_config_over_tftp"`) |
  | migrazioni | tenant 17 (`up` vuota; `down` riporta `tftp` → `http` e `secure_config_over_tftp` → `secure_config_over_http`); nessuna del controllo |
  | REST di piattaforma | `GET`/`PUT /platform/tftp`, `GET`/`PUT /platform/pnp` |
  | vista del tenant | `GET /{slug}/provisioning` con `tftp_url`, `pnp_networks`, `dhcp` (token mascherato senza `Phones: Scrittura`) |
  | ACL | nessun modulo nuovo; seed invariato (versione 7) |
  | audit | piattaforma `tftp.settings.set`, `pnp.settings.set` |
  | `check-security` | controllo 17 «TFTP e Plug-and-Play», errori e avvisi della spec §17 |
  | prova | sezione `16s` di `packaging/test/in-container-test.sh`, dopo la 16r e prima della «16p (seguito)», su debian-12 e alpine-3.22; interni 188 e 189 |

## Ordine e parallelismo (nota per l'esecutore)

- Il **Task 1** è il cancello: le sue risposte fissano la convivenza su 5060 e il ripiego (Task 4), le intestazioni di 200 e NOTIFY e gli URL per produttore (Task 4), le opzioni e i nomi chiesti dai client TFTP (Task 3), i valori DHCP (Task 5), gli strumenti e il reindirizzamento della 69 nella prova (Task 8). Se trova che serve una capability o un cambio del bind di Asterisk, ci si ferma e si chiede.
- Il **Task 2** (contratti: tipi, documenti di piattaforma, `Channel` e spostamento di `decide`, `LanShared` in `AppState`, task dei listener con avvii vuoti, stub) viene da solo, dopo il riallineamento su `develop` con il pezzo 4.
- Dopo il Task 2, **in parallelo** in worktree separati:
  - **Task 3** (server TFTP) — tocca solo `lan/tftp_proto.rs`, `lan/tftp.rs` e i suoi test;
  - **Task 4** (Plug-and-Play) — tocca solo `provisioning/pnp.rs` del dominio, `lan/pnp.rs`, `lan/ifaces.rs` e i suoi test;
  - **Task 5** (piattaforma, REST, validazioni, migrazione 17, controllo 17, guida DHCP, vista del tenant) — tocca solo `provisioning/lan.rs` (validazioni), `provisioning/dhcp.rs`, `migrations.rs`, `services/lan_provisioning.rs`, `lan/rest.rs`, `security/check.rs`, `services/phones.rs` e `provisioning/rest.rs`.
  `lan/mod.rs`, `provisioning/fetch.rs`, `tenant.rs` (`AppState`) e `main.rs` li scrive il Task 2: gli altri non li modificano, salvo le funzioni assegnate nel loro blocco. Le suite Mongo girano una alla volta, sotto lucchetto.
- Il **Task 6** (web) e il **Task 7** (TUI) dopo i Task 3-5, **in parallelo**. Il Task 6 scrive e committa per primi i testi condivisi e i tipi delle server function (Step 1); il Task 7 parte da quel commit.
- Il **Task 8** (prova end-to-end e documenti) alla fine, da solo.

## Review Focus

1. **Niente a chi non è fidato**: un RRQ o un SUBSCRIBE da un IP fuori dalla zona fidata (anche un host di trunk o un IP con un blocco scaduto) non riceve alcun byte. Test nel Task 3 (`untrusted_gets_no_reply`) e nel Task 4 (`pnp_untrusted_is_silent`), casi 6 e 15 della 16s.
2. **Configurazione cifrata mai in TFTP**: telefono con una linea `obbligatoria` o `preferita` (o trasporto `tls`) → ERROR 2, `last_refused` con `secure_config_over_tftp`, nessun byte del file; file comuni ancora serviti. Test nel Task 2 (`tftp_channel_refuses_secure_config`) e nel Task 3 (`secure_config_is_never_sent`), caso 8.
3. **Stessa decisione dell'HTTP**: per ogni file che `/_prov/` serve in HTTPS, il TFTP dà gli stessi byte; per ogni 404 dà ERROR 1 con gli stessi effetti (eventi, sconosciuti, `last_refused`); il refactor non cambia nessuna risposta HTTP. Test nel Task 2 (suite esistenti invariate) e nel Task 3 (`tftp_matches_https_bytes`).
4. **Asterisk intatto**: con il PnP acceso registrazioni e chiamate su 5060 continuano; il PnP non manda mai 4xx e non risponde mai a indirizzi diversi dalla sorgente. Test nel Task 4 (`reply_goes_to_source_only`, `non_pnp_traffic_is_ignored`), caso 16 della 16s.
5. **Tenant giusto**: la risposta PnP porta l'URL del solo tenant associato alla rete (prefisso più lungo), mai di un tenant sospeso, assente o senza HTTPS; un'associazione fuori dalla zona fidata è rifiutata al salvataggio e muta a runtime. Test nel Task 5 (`mapping_rules`, `orphan_mappings_are_reported`) e nel Task 4 (`longest_prefix_tenant_wins`).

---

### Task 1: Prove preliminari (cancello del piano)

**Files:**
- Create: `docs/progress/tasks/2026-12-07-prova-tftp-pnp.md`
- Create: `packaging/test/sipp/spike-tftp-pnp/` (sul modello di `packaging/test/sipp/spike-tls/`: prototipo TFTP e ascoltatore PnP in python3, `pjsip.conf` con `[transport-udp]` su `0.0.0.0:5060`, script della prova)
- Create: `crates/yggdrasil-telephony/tests/fixtures/pnp/` (un SUBSCRIBE e un NOTIFY d'esempio per produttore supportato: `yealink-subscribe.txt`, `yealink-notify.txt`, `snom-…`, `poly-…`, ed eventualmente `fanvil-…`, `grandstream-…`)

Domande della spec §21, ognuna con l'evidenza (fonte, comando, uscita) nel documento; dove la documentazione tace, **[ASSUNZIONE]**, e i fixture composti a mano lo dicono nel commento in testa.

- [ ] **Step 1: Client TFTP** contro il prototipo che registra i pacchetti: `tftp-hpa` di Debian 12, `tftp` di busybox su Alpine 3.22, `curl` (`--tftp-blksize`), uno script python3; forma del nome, modo, opzioni, reazione a OACK, ERROR, blocco finale vuoto, rollover. Reindirizzamento 69 → 6969 con nftables nel container del sistema in prova (possibile? il client accetta la risposta dalla porta effimera?).
- [ ] **Step 2: Porta 5060 condivisa e multicast** in un container con l'Asterisk 22.11 della release: bind su `224.0.1.75:5060` accanto ad Asterisk con `SO_REUSEADDR`, `SO_REUSEPORT` ed entrambi, con lo stesso utente e con un utente diverso, senza capability (`CapEff` 0); `IP_ADD_MEMBERSHIP` senza capability; consegna del multicast fra due container della stessa rete Docker; che cosa riceve e risponde Asterisk a un SUBSCRIBE `ua-profile` (codice, tempo, riga di `security.log`); il client riceve il nostro 200 e il NOTIFY; una REGISTER e una chiamata su 5060 nello stesso momento.
- [ ] **Step 3: Produttori** (spec §9.4 e §13, con i fixture): SUBSCRIBE e NOTIFY per Yealink, Snom, Poly, Fanvil, Grandstream (supportato o no); intestazioni attese nel 200 e nel NOTIFY (`Subscription-State`, `Content-Type`, URL e segnaposto); porta da cui il telefono accetta il NOTIFY; nomi chiesti in TFTP al primo avvio contro `parse_file_name`; opzioni DHCP 66 (forma `tftp://host:porta/percorso`), 160 e 43 (codifica) e precedenza fra DHCP e PnP. **Rust**: `socket2` 0.6 (data di pubblicazione più vecchia di due settimane, `set_reuse_port`, `join_multicast_v4`), `IP_MULTICAST_ALL` e `getifaddrs` con `libc`.
- [ ] **Step 4: Vincoli e commit.** In fondo al documento «Vincoli per i task successivi» con ogni contraddizione rispetto a spec e piano, la correzione e il task che la applica (in particolare: opzioni di bind del PnP, risposta di Asterisk, produttori supportati, valori DHCP, reindirizzamento della 69 nella prova). Se serve una capability o un cambio del bind di Asterisk: fermarsi e chiedere. Commit `test: prove preliminari del TFTP e del Plug-and-Play`.

### Task 2: Contratti — tipi, documenti, canale della decisione e cablaggio

**Files:**
- Create: `crates/yggdrasil-telephony/src/provisioning/lan.rs`, `crates/yggdrasil-telephony/src/provisioning/pnp.rs` (tipi e stub), `crates/yggdrasil-telephony/src/provisioning/dhcp.rs` (tipi e stub), `crates/yggdrasil-server/src/provisioning/fetch.rs`, `crates/yggdrasil-server/src/lan/mod.rs` (con `tftp_proto.rs`, `tftp.rs`, `pnp.rs`, `ifaces.rs`, `rest.rs` vuoti di comportamento), `crates/yggdrasil-server/src/services/lan_provisioning.rs` (stub)
- Modify: `crates/yggdrasil-telephony/src/provisioning/mod.rs`, `catalog.rs` (`FetchScheme::Tftp`), `model.rs` (`RefusedReason::SecureConfigOverTftp`, l'avviso `cifrato_rifiutato_in_chiaro` anche per il motivo nuovo), `crates/yggdrasil-server/src/provisioning/http.rs` (solo traduzione della `Decision` in risposta HTTP; il commento d'intestazione rimanda a `fetch.rs`), `provisioning/mod.rs`, `tenant.rs` (`AppState.lan`), `main.rs` (costruzione di `LanShared` e avvio di `lan::run`, non in modalità setup), `crates/yggdrasil-server/Cargo.toml` e `Cargo.toml` (`socket2`, versione del Task 1)
- Test: unitari in `lan.rs`, `pnp.rs`, `fetch.rs`, `lan/mod.rs`; `crates/yggdrasil-server/tests/provisioning_http.rs` (solo test nuovi in fondo, nessuna asserzione esistente toccata)

**Interfaces:**
- Consumes: Task 1 (vincoli, versione di `socket2`).
- Produces (in `yggdrasil_telephony::provisioning::lan`):
  - `pub const PLATFORM_TFTP_ID: &str = "tftp";` `pub const PLATFORM_PNP_ID: &str = "pnp";` `pub const TFTP_DEFAULT_PORT: u16 = 6969;` `pub const PNP_GROUP: Ipv4Addr` (224.0.1.75); `pub const PNP_PORT: u16 = 5060;` `pub const MAX_PNP_MAPPINGS: usize = 50;`
  - `struct TftpConfig { enabled, port, updated_at, updated_by }` (assente = `Default`, spento, 6969); `struct PnpMapping { network: Cidr, tenant: String }`; `struct PnpConfig { enabled, mappings: Vec<PnpMapping>, updated_at, updated_by }`;
  - `async fn load_tftp(control)`, `save_tftp(control, &TftpConfig)`, `load_pnp(control)`, `save_pnp(control, &PnpConfig)` (implementazione vera, piccola);
  - `fn pnp_tenant_for(ip: Ipv4Addr, mappings: &[PnpMapping]) -> Option<&PnpMapping>` (prefisso più lungo, vera);
  - `fn validate_tftp(&TftpConfig) -> Result<(), TelephonyError>` e `fn validate_pnp(&PnpConfig, trusted: &[Cidr], tenants: &[(String, TenantStatus)]) -> Result<(), TelephonyError>` (stub `Ok`, Task 5); `enum MappingProblem { NetworkNotTrusted, TenantMissing, TenantSuspended, ProvisioningOff, UrlNotHttps }` (serde `rete_non_fidata`, `tenant_assente`, `tenant_sospeso`, `provisioning_spento`, `url_non_https`, spec §11.1).
- Produces (in `pnp.rs` e `dhcp.rs`, stub per i Task 4 e 5): `struct PnpRequest { mac: Mac, vendor: Vendor, model: Option<String>, call_id, cseq, from, to, via: Vec<String>, contact: Option<String>, event: String }`, `fn parse_subscribe(bytes: &[u8]) -> Option<PnpRequest>` (stub `None`), `fn pnp_url(vendor, model, base: &str, mac) -> Option<String>` (stub `None`), `fn ok_response(&PnpRequest, local: SocketAddr, tag: &str) -> Vec<u8>` e `fn notify(&PnpRequest, local: SocketAddr, tag: &str, cseq: u32, url: &str) -> Vec<u8>` (stub vuoti); `struct DhcpHint { option: u8, vendors: Vec<Vendor>, value: String, note: String }`, `fn dhcp_guide(https_url: &str, tftp_url: Option<&str>) -> Vec<DhcpHint>` (stub vuoto).
- Produces (server):
  - `provisioning::fetch`: `enum Channel { Https, Http, Tftp }` con `fn is_plain(self) -> bool`; `struct Asked { ip, trusted, channel: Channel, token, file, user_agent }`; `Decision`, `Refusal`, `Effect`, `decide(state, &Asked) -> Decision` e `apply_refusal(state, &Asked, Refusal)` spostati da `http.rs` senza cambi; al passo 13 la condizione diventa `asked.channel.is_plain()` e il motivo `SecureConfigOverHttp` o `SecureConfigOverTftp` secondo il canale; `FetchScheme` del `last_fetch` dal canale;
  - `lan::LanShared { tftp: watch::Sender<TftpConfig>, pnp: watch::Sender<PnpConfig>, tftp_status: Mutex<ListenerStatus>, pnp_status: Mutex<ListenerStatus>, recent: Mutex<VecDeque<PnpSeen>>, counters, transfers: Arc<Semaphore> }` con `Default` (nei test porte e intervalli sostituibili); `struct ListenerStatus { listening: bool, error: Option<String>, groups: Vec<Ipv4Addr>, since: Option<DateTime> }`; `struct PnpSeen { at, ip, mac, vendor, model, outcome }`;
  - `lan::run(state, shutdown)`: carica i due documenti, segue i `watch` e chiama `tftp::serve(state, port, cancel)` e `pnp::serve(state, cancel)` (stub che ritornano subito), riprova ogni 60 s in caso di errore;
  - `lan::rest::platform_router()` (stub, nessuna rotta); `services::lan_provisioning` con le firme di `tftp_get`, `tftp_set`, `pnp_get`, `pnp_set` (stub).

- [ ] **Step 1: Scrivere i test falliti:** `fetch_scheme_tftp_serde`, `refused_reason_tftp_serde`, `tftp_config_absent_is_disabled_on_6969`, `pnp_config_absent_is_disabled`, `pnp_tenant_for_longest_prefix`, `mapping_problem_serde_values`, `channel_is_plain`; (`provisioning_http.rs`, test nuovi) `tftp_channel_serves_same_bytes_as_https` (chiamando `decide` con `Channel::Tftp`), `tftp_channel_refuses_secure_config` (Review Focus 2: `obbligatoria` e `preferita`, motivo `secure_config_over_tftp`), `tftp_channel_ignores_allow_plain_http`, `secure_warning_covers_tftp_reason`.
- [ ] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib provisioning`, poi `… -p yggdrasil-server --lib lan` e `… -p yggdrasil-server --lib fetch`, poi sotto lucchetto `… -p yggdrasil-server --test provisioning_http`. Atteso: FAIL.
- [ ] **Step 3: Implementare** tipi, spostamento di `decide`, stub e cablaggio (spec §6.2, §7). Nessun comportamento visibile cambia; nessun socket si apre con i documenti assenti.
- [ ] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto, una alla volta, `--test phones_api`, `--test public_routes` e `-p yggdrasil-telephony --test provisioning_store`. Atteso: PASS, asserzioni esistenti invariate (Review Focus 3) e `git status` senza `.snap` modificati.
- [ ] **Step 5: Commit** `feat: contratti del TFTP e del Plug-and-Play`.

### Task 3: Server TFTP (parallelo ai Task 4 e 5)

**Files:**
- Modify: `crates/yggdrasil-server/src/lan/tftp_proto.rs`, `crates/yggdrasil-server/src/lan/tftp.rs`
- Create: `crates/yggdrasil-server/tests/tftp_server.rs` (Mongo; client UDP di prova su `127.0.0.1`)

**Interfaces:**
- Consumes: Task 1 (nomi, opzioni e comportamenti dei client), Task 2 (`decide` con `Channel::Tftp`, `apply_refusal`, `LanShared`, `masked_path`, semaforo dei firmware di `ProvisioningShared`).
- Produces:
  - `tftp_proto`: `enum Packet { Rrq { name, mode, options }, Wrq, Data { block, bytes }, Ack { block }, Error { code, message }, Oack { options } }`, `fn parse(&[u8]) -> Result<Packet, ProtoError>`, `fn encode(&Packet) -> Vec<u8>`, `struct Negotiated { blksize, tsize, timeout }`, `fn negotiate(&options, file_len) -> (Negotiated, Option<Packet>)`, `fn split_name(&str) -> Option<(&str, &str)>` (token e file, `/` iniziale tolto), macchina a stati `Sender` pura (blocco, rollover, ACK duplicati, ritrasmissioni) guidata da eventi;
  - `tftp::serve(state, port, cancel)` vero: filtro d'ingresso della spec §8.2, tetti dei trasferimenti, traduzione della `Decision` (tabella della spec §8.3), firmware in streaming con il permesso condiviso, `last_fetch` all'ultimo ACK, stato e contatori in `LanShared`;
  - indirizzo d'ascolto e intervallo di ritrasmissione sostituibili nei test.

- [ ] **Step 1: Scrivere i test falliti:** (`tftp_proto.rs`) `parse_and_encode_round_trip`, `rrq_with_options`, `oversized_or_malformed_is_rejected`, `split_name_rules` (`/` iniziale, `..`, troppi separatori), `negotiate_clamps_blksize_and_reports_tsize`, `netascii_is_octet`, `sender_rollover_after_65535`, `duplicate_ack_does_not_retransmit`, `retries_then_gives_up`, `last_block_empty_on_exact_multiple`; (`tftp_server.rs`) `untrusted_gets_no_reply` (Review Focus 1: host di trunk compreso), `tftp_matches_https_bytes` (Review Focus 3: file Yealink, comune, due file Poly, file personalizzato), `unknown_token_is_error_1_with_event`, `unknown_mac_is_recorded`, `secure_config_is_never_sent` (Review Focus 2), `wrq_is_access_violation_and_writes_nothing`, `wrong_tid_gets_error_5`, `firmware_streams_with_shared_permit`, `busy_render_is_error_0`, `per_ip_and_global_limits`, `tenant_networks_apply`, `last_fetch_written_on_final_ack`, `port_change_rebinds`, `logs_mask_token_and_never_contain_passwords`.
- [ ] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --lib tftp_proto`, poi sotto lucchetto `… -p yggdrasil-server --test tftp_server`. Atteso: FAIL.
- [ ] **Step 3: Implementare.**
- [ ] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto `--test provisioning_http`. Atteso: PASS.
- [ ] **Step 5: Commit** `feat: server TFTP in sola lettura`.

### Task 4: Plug-and-Play SIP multicast (parallelo ai Task 3 e 5)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/pnp.rs`, `crates/yggdrasil-server/src/lan/pnp.rs`, `crates/yggdrasil-server/src/lan/ifaces.rs`
- Create: `crates/yggdrasil-telephony/tests/provisioning_pnp.rs` (snapshot `provisioning_pnp__*.snap`, fixture del Task 1), `crates/yggdrasil-server/tests/lan_pnp.rs` (Mongo)

**Interfaces:**
- Consumes: Task 1 (bind, risposta di Asterisk, intestazioni, URL per produttore), Task 2 (tipi, `LanShared`, `pnp_tenant_for`, `provisioning_url`, `effective`).
- Produces:
  - `pnp::parse_subscribe`, `pnp_url`, `ok_response`, `notify` veri (spec §9.2-§9.4), puri, con le intestazioni fissate dal Task 1;
  - `lan::pnp::handle(state, src: SocketAddrV4, bytes) -> Vec<Outgoing>` (decisione della spec §9.2 con i limiti e il registro, separata dal socket per i test) e `pnp::serve(state, cancel)` vero (socket con `socket2` come nei Valori, unione ai gruppi, invio da socket effimero, ritrasmissioni del NOTIFY);
  - `ifaces::trusted_local_ipv4(trusted: &[Cidr]) -> Vec<Ipv4Addr>` con `getifaddrs` (lista sostituibile nei test) e ricalcolo ogni 60 s o al cambio delle reti fidate.

- [ ] **Step 1: Scrivere i test falliti:** (`provisioning_pnp.rs`) `parses_task1_subscribes` (ogni fixture), `rejects_non_ua_profile_and_bad_mac`, `compact_event_header`, snapshot `yealink_ok_and_notify`, `snom_notify_with_model`, `poly_notify`; `pnp_url_per_vendor` (Gigaset e non supportati → `None`); `messages_never_echo_unbounded_input` (intestazioni ostili, CRLF, lunghezze); (`lan_pnp.rs`) `pnp_untrusted_is_silent` (Review Focus 1), `reply_goes_to_source_only` (Review Focus 4: `Via` e `Contact` verso un altro IP), `non_pnp_traffic_is_ignored` (REGISTER, INVITE, SUBSCRIBE `presence`: nessuna risposta), `longest_prefix_tenant_wins` (Review Focus 5), `silent_for_suspended_missing_or_http_tenant`, `unknown_mac_gets_url`, `limits_and_retransmission`, `recent_log_keeps_100_without_url`, `logs_never_contain_token`, `trusted_local_ipv4_filters_interfaces`.
- [ ] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_pnp`, poi sotto lucchetto `… -p yggdrasil-server --test lan_pnp`. Atteso: FAIL.
- [ ] **Step 3: Implementare.** Accettare i nuovi snapshot con `cargo insta review` solo dopo averli letti; nessun `.snap` esistente cambia.
- [ ] **Step 4: Eseguire** lo Step 2, poi `… -p yggdrasil-server --lib ifaces`. Atteso: PASS.
- [ ] **Step 5: Commit** `feat: Plug-and-Play SIP multicast`.

### Task 5: Piattaforma, REST, migrazione 17, controllo 17 e guida DHCP (parallelo ai Task 3 e 4)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/lan.rs` (solo `validate_tftp`, `validate_pnp`, `mapping_problems`), `crates/yggdrasil-telephony/src/provisioning/dhcp.rs`, `crates/yggdrasil-telephony/src/migrations.rs` (versione 17), `crates/yggdrasil-server/src/services/lan_provisioning.rs`, `crates/yggdrasil-server/src/lan/rest.rs`, `crates/yggdrasil-server/src/services/platform_audit.rs` (azioni), `crates/yggdrasil-server/src/security/check.rs` (controllo 17), `crates/yggdrasil-server/src/services/phones.rs` e `crates/yggdrasil-server/src/provisioning/rest.rs` (vista del tenant)
- Create: `crates/yggdrasil-server/tests/lan_api.rs` (Mongo), `crates/yggdrasil-telephony/tests/provisioning_dhcp.rs`
- Test: `crates/yggdrasil-server/tests/security_check.rs`, `phones_api.rs`, `crates/yggdrasil-telephony/tests/provisioning_store.rs`, `crates/yggdrasil-server/tests/backup_mongo.rs`

**Interfaces:**
- Consumes: Task 1 (valori DHCP), Task 2 (tipi, documenti, `LanShared`, firme dei servizi).
- Produces:
  - validazioni della spec §7.1-§7.2 (porta, rete dentro la zona fidata, tenant esistente, duplicati, tetto); `fn mapping_problems(&PnpConfig, trusted, tenants, platform) -> Vec<Option<MappingProblem>>`;
  - `services::lan_provisioning::{tftp_get, tftp_set, pnp_get, pnp_set}` con le viste della spec §11.1 (stato dal `LanShared`, `recent`), salvataggio, invio sul `watch` e audit `tftp.settings.set`/`pnp.settings.set` con gli oggetti della spec §16;
  - rotte `GET`/`PUT /platform/tftp` e `/platform/pnp` con `authenticate_platform_admin` e `require_client_addr`;
  - vista del tenant: `tftp_url`, `pnp_networks`, `dhcp` (spec §11.2), mascherati senza `Phones: Scrittura`;
  - `dhcp_guide` vera (spec §13, codifica dell'opzione 43 del Task 1);
  - migrazione 17 come nei Valori;
  - controllo 17 «TFTP e Plug-and-Play» con `CheckInput` che porta i due documenti, gli stati dei listener, le reti fidate, i problemi delle associazioni e i telefoni cifrati per tenant.

- [ ] **Step 1: Scrivere i test falliti:** (`provisioning_dhcp.rs`) `dhcp_guide_values` (66, 160, 43 con e senza TFTP), `option_43_encoding`; (`lan_api.rs`) `tftp_set_validates_port` (1023, 5060, 5061, 65536 → 422), `tftp_set_is_audited_and_notifies_listener`, `mapping_rules` (Review Focus 5: fuori zona fidata, tenant assente, duplicato, 51 voci → 422), `orphan_mappings_are_reported` (rete tolta, tenant sospeso, `public_url` in `http://`), `pnp_set_is_audited`, `tenant_session_cannot_reach_platform_lan`, `every_platform_route_requires_admin`; (`phones_api.rs`) `provisioning_view_has_tftp_pnp_and_dhcp`, `reader_sees_masked_token`; (`security_check.rs`) `lan_check_ok_errors_and_warnings` (spenti ok; listener in errore → errore; nessuna rete fidata, nessun gruppo, associazione orfana, telefoni cifrati con TFTP acceso → avviso); (`provisioning_store.rs`) `migration_17_up_and_down`; (`backup_mongo.rs`) `every_collection_is_classified_exactly_once` verde senza modifiche.
- [ ] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_dhcp`, poi sotto lucchetto, una alla volta, `… -p yggdrasil-server --test lan_api`, `--test phones_api`, `--test security_check`, `… -p yggdrasil-telephony --test provisioning_store`, `… -p yggdrasil-server --test backup_mongo`. Atteso: FAIL.
- [ ] **Step 3: Implementare.**
- [ ] **Step 4: Eseguire** le suite dello Step 2, poi sotto lucchetto `--test public_routes` (nessuna rotta pubblica nuova). Atteso: PASS.
- [ ] **Step 5: Commit** `feat: impostazioni di TFTP e Plug-and-Play, guida DHCP e controllo 17`.

### Task 6: Pannello web (parallelo al Task 7)

**Files:**
- Modify: `crates/yggdrasil-ui/src/phones.rs` (sezioni «TFTP», «Plug-and-Play», «Guida DHCP»), `crates/yggdrasil-ui/src/server/manage.rs` (`MANAGE_MESSAGES`), `crates/yggdrasil-ui/src/server/phones.rs` (viste e form di piattaforma e del tenant), `crates/yggdrasil-ui/src/pages/provisioning.rs` (schede di piattaforma), `crates/yggdrasil-ui/src/pages/phones.rs` (Card «Rete locale» nella scheda «Impostazioni»), `crates/yggdrasil-server/src/ui_phones.rs`, `crates/yggdrasil-server/src/ui_auth.rs` (`UI_PAGES`, `UI_SERVER_FNS`)
- Test: nuovo `crates/yggdrasil-server/tests/ui_lan_provisioning.rs` (Mongo), `ui_phones.rs`, `ui_routes_declared.rs`, `crates/yggdrasil-ui/tests/no_raw_controls.rs`, `crates/yggdrasil-ui/tests/security_text.rs`

**Interfaces:**
- Consumes: Task 3, 4 e 5 (servizi, viste, stati).
- Produces: in `yggdrasil_ui::phones` almeno `TAB_TFTP = "TFTP"`, `TAB_PNP = "Plug-and-Play"`, `LAN_CARD_TITLE = "Rete locale"`, `DHCP_GUIDE_TITLE = "Guida DHCP"`, `TFTP_OFF_NOTE`, `TOKEN_IN_LAN_NOTE`, `PORT_69_HELP` (nftables e iptables), `fn listener_label(&ListenerStatusView) -> &'static str`, `fn mapping_problem_label(MappingProblem) -> &'static str`, `CONFIRM_REMAP`, i messaggi dei 422 della spec. Tutti i messaggi che arrivano al browser in `MANAGE_MESSAGES`.

- [ ] **Step 1: Scrivere e committare per primi** i testi di `yggdrasil-ui` e i tipi delle server function (commit `feat: testi condivisi del TFTP e del Plug-and-Play`): il Task 7 parte da qui.
- [ ] **Step 2: Scrivere i test falliti:** (`ui_lan_provisioning.rs`) schede «TFTP» e «Plug-and-Play» 200 per l'amministratore e rifiutate per un utente del tenant; stato, errore del bind e guida della 69; associazioni con i problemi; 422 mostrati; ultime richieste senza token; (`ui_phones.rs`) Card «Rete locale» con URL TFTP mascherato per `Lettura`, reti PnP e guida DHCP; (`security_text.rs`) ogni testo nuovo in `MANAGE_MESSAGES`.
- [ ] **Step 3: Eseguire** sotto lucchetto `… --test ui_lan_provisioning`, `--test ui_phones`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test ui_routes_declared`, `… -p yggdrasil-ui --test no_raw_controls` e `… -p yggdrasil-ui --test security_text`. Atteso: FAIL.
- [ ] **Step 4: Implementare** con Tabs, Card, Switch, Input, Badge, Select, Data Grid, Table, Button, Alert, AlertDialog e toast Sonner (spec §14), a tutta larghezza.
- [ ] **Step 5: Eseguire i test.** Atteso: PASS. Screenshot chiaro e scuro a 1440 e a 390 delle schede «TFTP» (in ascolto, con errore) e «Plug-and-Play» (con un'associazione orfana) e della Card «Rete locale»; guardati, correggere quello che si taglia o esce dalla scheda.
- [ ] **Step 6: Commit** `feat: TFTP e Plug-and-Play nel pannello`.

### Task 7: TUI (parallelo al Task 6, dopo il suo Step 1)

**Files:**
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `crates/yggdrasil-tui/src/ui/provisioning.rs`, `crates/yggdrasil-tui/src/ui/mod.rs`, `crates/yggdrasil-server/src/tui_channel/phones.rs` (operazioni di piattaforma e vista del tenant), `crates/yggdrasil-server/src/tui_channel/dispatch.rs`
- Create: `crates/yggdrasil-tui/tests/render_lan_provisioning.rs`
- Test: `crates/yggdrasil-tui/tests/render_lan_provisioning.rs`, `render_phones.rs`, `crates/yggdrasil-server/tests/tui_channel.rs` (Mongo)

**Interfaces:**
- Consumes: Task 3, 4 e 5 (servizi), Task 6 Step 1 (testi).
- Produces: `Op::TftpGet`, `Op::TftpSet { enabled, port }`, `Op::PnpGet`, `Op::PnpSet { enabled, mappings }` con nomi `tftp_get`, `tftp_set`, `pnp_get`, `pnp_set` in `Op::name`, solo con la sessione di piattaforma; campi `tftp_url`, `pnp_networks`, `dhcp` nella vista esistente del provisioning del tenant.

- [ ] **Step 1: Scrivere i test falliti:** render delle sezioni TFTP (in ascolto, spento, errore) e Plug-and-Play (associazioni con problemi, ultime richieste), guida DHCP nella vista del tenant; in `tui_channel.rs` le quattro operazioni con gli stessi codici e messaggi della REST, rifiutate per una sessione del tenant, e `tftp_get`/`pnp_get` con il JSON che usa la prova.
- [ ] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-tui --test render_lan_provisioning`, poi sotto lucchetto `… -p yggdrasil-server --test tui_channel`. Atteso: FAIL.
- [ ] **Step 3: Implementare** con i testi di `yggdrasil-ui`.
- [ ] **Step 4: Eseguire i test,** più `… -p yggdrasil-tui --test render_phones`. Atteso: PASS.
- [ ] **Step 5: Commit** `feat: TFTP e Plug-and-Play nella TUI`.

### Task 8: Prova end-to-end 16s e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16s` dopo la 16r, prima della «16p (seguito)»), `packaging/test/sipp/Dockerfile` (`tftp-hpa`, `curl`, `busybox` se mancano, versioni di Debian 12), `packaging/test/sipp/run.sh` (comandi `tftp-get`, `pnp-subscribe`), `packaging/install-test.sh` (solo se servono porte, `NET_ADMIN` per nftables o file in più), `README.md`, `packaging/README.md`, `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`
- Create: `packaging/test/sipp/tftpclient.py` (opzioni, WRQ, TID sbagliato), `packaging/test/sipp/pnpclient.py` (SUBSCRIBE dei fixture del Task 1, attesa di 200 e NOTIFY)

**Interfaces:**
- Consumes: tutto.
- Produces: la sezione 16s con i 22 casi della spec §19, riuso della configurazione `direct_tls`, della CA e di `prov-ca`/`prov-get` della 16o; interni 188-189 e tre telefoni propri (numeri e MAC verificati liberi rispetto a 16o-16r), ripuliti a fine sezione insieme a firmware di prova, associazioni, TFTP, PnP e TLS di piattaforma.

- [ ] **Step 1: Scrivere la sezione 16s**: preparazione (interni, telefoni, SHA-256 dei file in HTTPS, firmware finto da 3 MiB, reti fidate) e i 22 casi; il caso 12 usa il reindirizzamento della 69 solo se il Task 1 l'ha trovato possibile nel container; il caso 16 controlla registrazione e chiamata su 5060 con il PnP acceso.
- [ ] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [ ] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0, 16o-16s verdi.
- [ ] **Step 4: Lo stesso su `alpine-3.22`.** Atteso: exit 0, 16o-16s verdi.
- [ ] **Step 5: Eseguire i test per crate e per suite, uno alla volta** (mai l'intera workspace), più clippy e fmt. Atteso: 0 falliti, nessun container rimasto, nessun `.snap` esistente modificato.
- [ ] **Step 6: Aggiornare README, `packaging/README.md`, roadmap, JOURNAL e STATE** con esiti, numero di verifiche per sistema, limiti reali (nessun telefono fisico; PnP provato con i SUBSCRIBE registrati; parti **[ASSUNZIONE]** del Task 1 da confermare su hardware; reindirizzamento della 69 provato o no) e i Ruling di questo piano.
- [ ] **Step 7: Commit** `test: prova end-to-end del TFTP e del Plug-and-Play`.

---

## Ruling del piano

1. Ruling: il Task 2 sposta `decide` in `provisioning/fetch.rs` con `Channel` e scrive il passo del canale sicuro per il TFTP — è la parte che tocca la rotta pubblica, e farla prima con le suite esistenti invariate isola il rischio prima del parallelo — costo: il Task 2 è più lungo di un task di soli contratti.
2. Ruling: `load_*`/`save_*` e `pnp_tenant_for` veri nel Task 2, validazioni nel Task 5 — i Task 3 e 4 ne hanno bisogno per girare, e sono poche righe — costo: i test delle validazioni arrivano solo nel Task 5.
3. Ruling: la decisione del PnP (`lan::pnp::handle`) separata dal socket, e il TFTP con indirizzo e tempi sostituibili — i test girano su `127.0.0.1` con porte effimere senza multicast vero, così due agenti in parallelo non si contendono porte — costo: il multicast vero e la convivenza con Asterisk si provano solo nel Task 1 e nella 16s.
4. Ruling: suite nuove (`tftp_server`, `provisioning_pnp`, `lan_pnp`, `lan_api`, `provisioning_dhcp`, `ui_lan_provisioning`, `render_lan_provisioning`) invece di allargare quelle esistenti — i task paralleli non toccano lo stesso file e le asserzioni esistenti restano la prova della compatibilità — costo: sette file di test in più.
5. Ruling: TFTP (Task 3), PnP (Task 4) e piattaforma (Task 5) separati per file — `lan/tftp*.rs` contro `lan/pnp.rs`/`ifaces.rs`/`pnp.rs` del dominio contro servizi, REST e controlli — il merge resta meccanico — costo: `lan/mod.rs` resta fermo dopo il Task 2, quindi una mancanza scoperta dopo richiede un piccolo commit di contratto.
6. Ruling: la 16s gira dopo la 16r dentro la `direct_tls` della 16o, con interni 188-189 e telefoni propri — riusa CA, certificato, TLS di piattaforma e strumenti — costo: la 16s dipende dalla 16o e dalla 16r.
7. Ruling: prima del Task 2 il branch si riallinea su `develop` con il pezzo 4 unito — il TFTP usa `needs_secure_channel()` e la regola del canale sicuro del pezzo 4 — costo: il piano aspetta il merge del pezzo 4.
8. Ruling: nessuna ondata finale di revisione pianificata in anticipo — si aggiunge come Task 9 solo se la revisione finale trova problemi, come nei pezzi 3 e 4 — costo nullo.
