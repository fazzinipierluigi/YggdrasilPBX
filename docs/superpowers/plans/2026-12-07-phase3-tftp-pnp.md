# TFTP integrato e guida DHCP (Fase 3, pezzo 5) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** server TFTP nel binario, in sola lettura, spento di default, su UDP 6969 (la 69 con un reindirizzamento documentato), che risponde solo alle reti fidate, solo con il token nel percorso e mai con una configurazione cifrata, servendo gli stessi file di `/_prov/`; guida DHCP (66, 160, 43 come esempio); controllo 17 di `check-security`; REST, web, TUI e audit; prova end-to-end 16s. Il Plug-and-Play SIP multicast è rinviato alla Fase 11 per decisione dell'utente (spec §1); Asterisk non cambia.

**Architecture:**
- **Dominio** in `crates/yggdrasil-telephony/src/provisioning/`: file nuovi `tftp.rs` (`platform_config/tftp`, validazione della porta, lettura del nome TFTP) e `dhcp.rs` (guida DHCP, funzione pura); `catalog.rs` (`FetchScheme::Tftp`), `model.rs` (`RefusedReason::SecureConfigOverTftp`); `migrations.rs` (17).
- **Server** in `crates/yggdrasil-server/src/`: `provisioning/fetch.rs` nuovo (la `decide` di `http.rs` spostata e resa indipendente dal canale con `Channel::{Https, Http, Tftp}`); modulo nuovo `tftp/` (`mod.rs` con `TftpShared` e il task che apre e chiude il listener, `proto.rs` parser e macchina a stati pure, `server.rs` listener e trasferimenti, `rest.rs` di piattaforma); `services/tftp.rs`; `security/check.rs` (controllo 17); `services/phones.rs` e `provisioning/rest.rs` (vista del tenant).
- **UI e TUI** sul modello dei pezzi precedenti: testi in `crates/yggdrasil-ui/src/phones.rs`.

**Tech Stack:** Rust (Axum 0.8, `tokio::net::UdpSocket` senza opzioni di socket, nessuna dipendenza nuova, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `insta`, `tftp-hpa` e `curl` (Debian 12), `busybox-extras` (Alpine 3.22), python3 e nftables nei container della prova.

**Spec:** `docs/superpowers/specs/2026-12-07-phase3-tftp-pnp-design.md` (autorità). Se l'esecutore la sposta, aggiorna questo riferimento nello stesso commit. Le prove del Task 1 e i loro vincoli: `docs/progress/tasks/2026-12-07-prova-tftp-pnp.md`.

## Global Constraints

- **Git**
  - Branch `feat/phase3-tftp-pnp` da `develop` (`794d0bf`); spec e piano sono i primi commit. Prima del Task 2 il branch si riallinea su `develop` con il pezzo 4 unito (spec §18): senza il pezzo 4 in `develop` il Task 2 non parte.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON come nella spec (`tftp`, `secure_config_over_tftp`, `tftp_url`, `dhcp`, `assumption`). I testi degli ERROR TFTP restano in inglese ASCII (li legge il firmware).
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
  - I test con socket UDP veri si legano solo a `127.0.0.1` con porta 0 (mai 69 né 6969 fisse): due agenti in parallelo non si contendono porte.
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC e `install.sh` non cambiano; `pjsip.conf` e la configurazione di Asterisk non cambiano. Solo il container di prova della 16s riceve `NET_ADMIN`, per la regola nftables del reindirizzamento della 69.
- **Segreti:**
  - Token di provisioning e password SIP mai in log, audit, eventi di sicurezza, risposte REST ai non autorizzati, HTML né backup oltre quanto già previsto dal pezzo 1.
  - Percorso TFTP nei log sempre come `masked_path` (`***/<file>`); test con il log catturato nel Task 3.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI nel crate `yggdrasil-ui`; ogni messaggio che arriva al browser in `MANAGE_MESSAGES` (`crates/yggdrasil-ui/src/server/manage.rs`). Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Compatibilità:** con il TFTP spento nessun socket nuovo si apre e la rotta `/_prov/` risponde byte per byte come oggi. Le suite esistenti `provisioning_http`, `phones_api`, `public_routes` e gli snapshot `insta` esistenti (`crates/yggdrasil-telephony/tests/snapshots/*.snap`) non cambiano in nessun task: un `.snap` esistente modificato o un'asserzione esistente riscritta è un errore, non un aggiornamento da accettare.
- **Valori**

  | Voce | Valore |
  |---|---|
  | TFTP | `tokio::net::UdpSocket::bind("0.0.0.0:<port>")`, `port` predefinita 6969, da 1024 a 65535, mai 5060 né 5061; un socket `0.0.0.0:0` per trasferimento; solo RRQ; WRQ → ERROR 2 |
  | ingresso | solo `Verdict::Trusted` da zona fidata o loopback (`implicit_trusted` vuoto); altrimenti nessuna risposta, contatore `refused_untrusted` |
  | nome | `<token>/<file>` e `/<token>/<file>`; `<token>/snom<tipo>/snom<tipo>-firmware.htm` letto come `snom<tipo>-firmware.htm`; `is_valid_token`/`is_valid_file_name` del pezzo 1; nomi per cui `parse_file_name` dà `None` → ERROR 1 senza evento |
  | modo | `octet`; `netascii` servito come `octet` (obbligatorio per `tftp-hpa`); altri → ERROR 0 «Unsupported mode» |
  | opzioni | OACK solo se il RRQ ha opzioni riconosciute e solo con quelle; `blksize` 8-65464 risposta `min(x, 1428)`; `tsize=0` riempito con la dimensione; `timeout` 1-10 s; altre ignorate |
  | trasferimenti | 64 in tutto, 4 per IP; timeout predefinito 2 s, 5 ritrasmissioni; 30 minuti al massimo; blocco finale vuoto sui multipli; rollover del blocco a 0; file non firmware al massimo 1 MiB |
  | risposte | `Refuse` → ERROR 1 «File not found»; `SecureRefused` e WRQ → ERROR 2 «Access violation»; `Busy`/pieno → ERROR 0 «Server busy, retry»; errore interno → ERROR 0 «Server error»; TID sbagliato → ERROR 5 «Unknown transfer ID» |
  | documento nuovo | controllo `platform_config/_id: "tftp"` (`enabled`, `port`, `updated_at`, `updated_by`) |
  | campi nuovi | `FetchScheme::Tftp` (`"tftp"`), `RefusedReason::SecureConfigOverTftp` (`"secure_config_over_tftp"`) |
  | migrazioni | tenant 17 (`up` vuota; `down` riporta `tftp` → `http` e `secure_config_over_tftp` → `secure_config_over_http`); nessuna del controllo |
  | REST di piattaforma | `GET`/`PUT /platform/tftp` |
  | vista del tenant | `GET /{slug}/provisioning` con `tftp_url` e `dhcp` (token mascherato senza `Phones: Scrittura`) |
  | guida DHCP | `DhcpHint { option, vendors, value, note, assumption }`, valori della spec §11; la 43 solo come esempio TLV |
  | ACL | nessun modulo nuovo; seed invariato (versione 7) |
  | audit | piattaforma `tftp.settings.set` |
  | `check-security` | controllo 17 «TFTP», errori e avvisi della spec §17 |
  | prova | sezione `16s` di `packaging/test/in-container-test.sh`, dopo la 16r e prima della «16p (seguito)», su debian-12 e alpine-3.22; interni 188 e 189; 17 casi |

## Ordine e parallelismo (nota per l'esecutore)

- Il **Task 1** (prove preliminari) è chiuso: il suo testo resta com'era, con le domande sul Plug-and-Play che hanno portato al rinvio. I suoi «Vincoli per i task successivi» sono già nella spec e in questo piano.
- Il **Task 2** (contratti: tipi, documento di piattaforma, `Channel` e spostamento di `decide`, `TftpShared` in `AppState`, task del listener con avvio vuoto, stub) viene da solo, dopo il riallineamento su `develop` con il pezzo 4.
- Dopo il Task 2, **in parallelo** in worktree separati:
  - **Task 3** (server TFTP) — tocca solo `tftp/proto.rs`, `tftp/server.rs` e i suoi test;
  - **Task 4** (piattaforma, REST, migrazione 17, controllo 17, guida DHCP, vista del tenant) — tocca solo `provisioning/tftp.rs` (validazione), `provisioning/dhcp.rs`, `migrations.rs`, `services/tftp.rs`, `tftp/rest.rs`, `services/platform_audit.rs`, `security/check.rs`, `services/phones.rs` e `provisioning/rest.rs`.
  `tftp/mod.rs`, `provisioning/fetch.rs`, `tenant.rs` (`AppState`) e `main.rs` li scrive il Task 2: gli altri non li modificano, salvo le funzioni assegnate nel loro blocco. Le suite Mongo girano una alla volta, sotto lucchetto.
- Il **Task 5** (web) e il **Task 6** (TUI) dopo i Task 3 e 4, **in parallelo**. Il Task 5 scrive e committa per primi i testi condivisi e i tipi delle server function (Step 1); il Task 6 parte da quel commit.
- Il **Task 7** (prova end-to-end e documenti) alla fine, da solo.

## Review Focus

1. **Niente a chi non è fidato**: un RRQ da un IP fuori dalla zona fidata (anche un host di trunk o un IP con un blocco scaduto) non riceve alcun byte. Test nel Task 3 (`untrusted_gets_no_reply`), caso 6 della 16s.
2. **Configurazione cifrata mai in TFTP**: telefono con una linea `obbligatoria` o `preferita` (o trasporto `tls`) → ERROR 2, `last_refused` con `secure_config_over_tftp`, nessun byte del file; file comuni ancora serviti. Test nel Task 2 (`tftp_channel_refuses_secure_config`) e nel Task 3 (`secure_config_is_never_sent`), caso 8.
3. **Stessa decisione dell'HTTP**: per ogni file che `/_prov/` serve in HTTPS, il TFTP dà gli stessi byte; per ogni 404 dà ERROR 1 con gli stessi effetti (eventi, sconosciuti, `last_refused`); il refactor non cambia nessuna risposta HTTP. Test nel Task 2 (suite esistenti invariate) e nel Task 3 (`tftp_matches_https_bytes`), casi 3-5.
4. **Client reali**: `tftp-hpa` in `netascii` senza opzioni, busybox con il solo `tsize`, curl con le tre opzioni; OACK solo con le opzioni ricevute e `tsize` riempito; `/` iniziale tollerato; rollover a 0. Test nel Task 3 (`oack_only_echoes_received_options`, `netascii_is_octet`, `sender_rollover_after_65535`), caso 4.
5. **Nessun privilegio e Asterisk intatto**: unità, script OpenRC, `install.sh` e `pjsip.conf` invariati; `CapEff` del servizio a zero con il TFTP acceso. Verifica nel caso 2 della 16s e nel diff finale del branch.

---

### Task 1: Prove preliminari (cancello del piano)

**Files:**
- Create: `docs/progress/tasks/2026-12-07-prova-tftp-pnp.md`
- Create: `packaging/test/sipp/spike-tftp-pnp/` (sul modello di `packaging/test/sipp/spike-tls/`: prototipo TFTP e ascoltatore PnP in python3, `pjsip.conf` con `[transport-udp]` su `0.0.0.0:5060`, script della prova)
- Create: `crates/yggdrasil-telephony/tests/fixtures/pnp/` (un SUBSCRIBE e un NOTIFY d'esempio per produttore supportato: `yealink-subscribe.txt`, `yealink-notify.txt`, `snom-…`, `poly-…`, ed eventualmente `fanvil-…`, `grandstream-…`)

Domande della spec §21, ognuna con l'evidenza (fonte, comando, uscita) nel documento; dove la documentazione tace, **[ASSUNZIONE]**, e i fixture composti a mano lo dicono nel commento in testa.

- [x] **Step 1: Client TFTP** contro il prototipo che registra i pacchetti: `tftp-hpa` di Debian 12, `tftp` di busybox su Alpine 3.22, `curl` (`--tftp-blksize`), uno script python3; forma del nome, modo, opzioni, reazione a OACK, ERROR, blocco finale vuoto, rollover. Reindirizzamento 69 → 6969 con nftables nel container del sistema in prova (possibile? il client accetta la risposta dalla porta effimera?).
- [x] **Step 2: Porta 5060 condivisa e multicast** in un container con l'Asterisk 22.11 della release: bind su `224.0.1.75:5060` accanto ad Asterisk con `SO_REUSEADDR`, `SO_REUSEPORT` ed entrambi, con lo stesso utente e con un utente diverso, senza capability (`CapEff` 0); `IP_ADD_MEMBERSHIP` senza capability; consegna del multicast fra due container della stessa rete Docker; che cosa riceve e risponde Asterisk a un SUBSCRIBE `ua-profile` (codice, tempo, riga di `security.log`); il client riceve il nostro 200 e il NOTIFY; una REGISTER e una chiamata su 5060 nello stesso momento.
- [x] **Step 3: Produttori** (spec §9.4 e §13, con i fixture): SUBSCRIBE e NOTIFY per Yealink, Snom, Poly, Fanvil, Grandstream (supportato o no); intestazioni attese nel 200 e nel NOTIFY (`Subscription-State`, `Content-Type`, URL e segnaposto); porta da cui il telefono accetta il NOTIFY; nomi chiesti in TFTP al primo avvio contro `parse_file_name`; opzioni DHCP 66 (forma `tftp://host:porta/percorso`), 160 e 43 (codifica) e precedenza fra DHCP e PnP. **Rust**: `socket2` 0.6 (data di pubblicazione più vecchia di due settimane, `set_reuse_port`, `join_multicast_v4`), `IP_MULTICAST_ALL` e `getifaddrs` con `libc`.
- [x] **Step 4: Vincoli e commit.** In fondo al documento «Vincoli per i task successivi» con ogni contraddizione rispetto a spec e piano, la correzione e il task che la applica (in particolare: opzioni di bind del PnP, risposta di Asterisk, produttori supportati, valori DHCP, reindirizzamento della 69 nella prova). Se serve una capability o un cambio del bind di Asterisk: fermarsi e chiedere. Commit `test: prove preliminari del TFTP e del Plug-and-Play`.

### Task 2: Contratti — tipi, documento, canale della decisione e cablaggio

**Files:**
- Create: `crates/yggdrasil-telephony/src/provisioning/tftp.rs`, `crates/yggdrasil-telephony/src/provisioning/dhcp.rs` (tipi e stub), `crates/yggdrasil-server/src/provisioning/fetch.rs`, `crates/yggdrasil-server/src/tftp/mod.rs` (con `proto.rs`, `server.rs`, `rest.rs` vuoti di comportamento), `crates/yggdrasil-server/src/services/tftp.rs` (stub)
- Modify: `crates/yggdrasil-telephony/src/provisioning/mod.rs`, `catalog.rs` (`FetchScheme::Tftp`), `model.rs` (`RefusedReason::SecureConfigOverTftp`, l'avviso `cifrato_rifiutato_in_chiaro` anche per il motivo nuovo), `crates/yggdrasil-server/src/provisioning/http.rs` (solo traduzione della `Decision` in risposta HTTP; il commento d'intestazione rimanda a `fetch.rs`), `provisioning/mod.rs`, `lib.rs`, `tenant.rs` (`AppState.tftp`), `main.rs` (costruzione di `TftpShared` e avvio di `tftp::run`, non in modalità setup)
- Test: unitari in `provisioning/tftp.rs`, `fetch.rs`, `tftp/mod.rs`; `crates/yggdrasil-server/tests/provisioning_http.rs` (solo test nuovi in fondo, nessuna asserzione esistente toccata)

**Interfaces:**
- Consumes: Task 1 (vincoli).
- Produces (in `yggdrasil_telephony::provisioning::tftp`):
  - `pub const PLATFORM_TFTP_ID: &str = "tftp";` `pub const TFTP_DEFAULT_PORT: u16 = 6969;`
  - `struct TftpConfig { enabled, port, updated_at, updated_by }` (assente = `Default`, spento, 6969); `async fn load_tftp(control)` e `save_tftp(control, &TftpConfig)` (implementazione vera, piccola); `fn validate_tftp(&TftpConfig) -> Result<(), TelephonyError>` (stub `Ok`, Task 4);
  - `fn split_tftp_name(name: &str) -> Option<(&str, Cow<str>)>` (token e file, spec §8.3: `/` iniziale, forma Snom con un segmento in più; vera, piccola).
- Produces (in `dhcp.rs`, stub per il Task 4): `struct TftpTarget { host: String, port: u16, token_path: String }`, `struct DhcpHint { option: u8, vendors: Vec<Vendor>, value: String, note: String, assumption: bool }`, `fn dhcp_guide(https_url: &str, tftp: Option<&TftpTarget>) -> Vec<DhcpHint>` (stub vuoto).
- Produces (server):
  - `provisioning::fetch`: `enum Channel { Https, Http, Tftp }` con `fn is_plain(self) -> bool`; `struct Asked { ip, trusted, channel: Channel, token, file, user_agent }`; `Decision`, `Refusal`, `Effect`, `decide(state, &Asked) -> Decision` e `apply_refusal(state, &Asked, Refusal)` spostati da `http.rs` senza cambi; al passo 13 la condizione diventa `asked.channel.is_plain()` e il motivo `SecureConfigOverHttp` o `SecureConfigOverTftp` secondo il canale; `FetchScheme` del `last_fetch` dal canale;
  - `tftp::TftpShared { config: watch::Sender<TftpConfig>, status: Mutex<ListenerStatus>, refused_untrusted: AtomicU64, transfers: Arc<Semaphore>, bind_addr: IpAddr, retry: Duration }` con `Default` (nei test indirizzo `127.0.0.1` e tempi sostituibili); `struct ListenerStatus { listening: bool, error: Option<String>, since: Option<DateTime>, port: u16 }`;
  - `tftp::run(state, shutdown)`: carica il documento, segue il `watch` e chiama `tftp::server::serve(state, port, cancel)` (stub che ritorna subito), riprova ogni 60 s in caso di errore;
  - `tftp::rest::platform_router()` (stub, nessuna rotta); `services::tftp` con le firme di `tftp_get` e `tftp_set` (stub).

- [x] **Step 1: Scrivere i test falliti:** `fetch_scheme_tftp_serde`, `refused_reason_tftp_serde`, `tftp_config_absent_is_disabled_on_6969`, `split_tftp_name_rules` (`tok/f`, `/tok/f`, forma Snom con lo stesso tipo e con un tipo diverso, `..`, due separatori), `channel_is_plain`; (`provisioning_http.rs`, test nuovi) `tftp_channel_serves_same_bytes_as_https` (chiamando `decide` con `Channel::Tftp`), `tftp_channel_refuses_secure_config` (Review Focus 2: `obbligatoria` e `preferita`, motivo `secure_config_over_tftp`), `tftp_channel_ignores_allow_plain_http`, `secure_warning_covers_tftp_reason`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib provisioning`, poi `… -p yggdrasil-server --lib tftp` e `… -p yggdrasil-server --lib fetch`, poi sotto lucchetto `… -p yggdrasil-server --test provisioning_http`. Atteso: FAIL.
- [x] **Step 3: Implementare** tipi, spostamento di `decide`, stub e cablaggio (spec §7.2, §9). Nessun comportamento visibile cambia; nessun socket si apre con il documento assente.
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto, una alla volta, `--test phones_api`, `--test public_routes` e `-p yggdrasil-telephony --test provisioning_store`. Atteso: PASS, asserzioni esistenti invariate (Review Focus 3) e `git status` senza `.snap` modificati.
- [x] **Step 5: Commit** `feat: contratti del TFTP`.

### Task 3: Server TFTP (parallelo al Task 4)

**Files:**
- Modify: `crates/yggdrasil-server/src/tftp/proto.rs`, `crates/yggdrasil-server/src/tftp/server.rs`
- Create: `crates/yggdrasil-server/tests/tftp_server.rs` (Mongo; client UDP di prova su `127.0.0.1`)

**Interfaces:**
- Consumes: Task 1 (comportamenti dei client), Task 2 (`decide` con `Channel::Tftp`, `apply_refusal`, `split_tftp_name`, `TftpShared`, `masked_path`, semaforo dei firmware di `ProvisioningShared`).
- Produces:
  - `tftp::proto`: `enum Packet { Rrq { name, mode, options }, Wrq, Data { block, bytes }, Ack { block }, Error { code, message }, Oack { options } }`, `fn parse(&[u8]) -> Result<Packet, ProtoError>`, `fn encode(&Packet) -> Vec<u8>`, `struct Negotiated { blksize, tsize, timeout }`, `fn negotiate(&options, file_len) -> (Negotiated, Option<Packet>)` (OACK solo con le opzioni ricevute e riconosciute), macchina a stati `Sender` pura (blocco, rollover, blocco finale vuoto, ACK duplicati, ritrasmissioni) guidata da eventi;
  - `tftp::server::serve(state, port, cancel)` vero: filtro d'ingresso della spec §8.2, tetti dei trasferimenti, traduzione della `Decision` (tabella della spec §8.3), firmware in streaming con il permesso condiviso, `last_fetch` all'ultimo ACK, stato e contatori in `TftpShared`.

- [x] **Step 1: Scrivere i test falliti:** (`proto.rs`) `parse_and_encode_round_trip`, `rrq_with_options`, `oversized_or_malformed_is_rejected`, `oack_only_echoes_received_options` (nessuna opzione → nessun OACK; solo `tsize=0` → OACK con la dimensione; opzione sconosciuta tolta), `negotiate_clamps_blksize`, `netascii_is_octet`, `unsupported_mode_is_error_0`, `sender_rollover_after_65535`, `duplicate_ack_does_not_retransmit`, `retries_then_gives_up`, `last_block_empty_on_exact_multiple_and_empty_file`; (`tftp_server.rs`) `untrusted_gets_no_reply` (Review Focus 1: host di trunk compreso), `tftp_matches_https_bytes` (Review Focus 3: file Yealink, comune, due file Poly, file personalizzato, con e senza `/` iniziale), `unknown_token_is_error_1_with_event`, `unknown_name_is_error_1_without_event` (`.boot`), `snom_firmware_path_with_directory`, `unknown_mac_is_recorded`, `secure_config_is_never_sent` (Review Focus 2), `wrq_is_access_violation_and_writes_nothing`, `wrong_tid_gets_error_5`, `firmware_streams_with_shared_permit`, `busy_render_is_error_0`, `per_ip_and_global_limits`, `tenant_networks_apply`, `last_fetch_written_on_final_ack`, `port_change_rebinds`, `logs_mask_token_and_never_contain_passwords`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --lib tftp`, poi sotto lucchetto `… -p yggdrasil-server --test tftp_server`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto `--test provisioning_http`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: server TFTP in sola lettura`.

### Task 4: Piattaforma, REST, migrazione 17, controllo 17 e guida DHCP (parallelo al Task 3)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/tftp.rs` (solo `validate_tftp`), `crates/yggdrasil-telephony/src/provisioning/dhcp.rs`, `crates/yggdrasil-telephony/src/migrations.rs` (versione 17), `crates/yggdrasil-server/src/services/tftp.rs`, `crates/yggdrasil-server/src/tftp/rest.rs`, `crates/yggdrasil-server/src/services/platform_audit.rs` (azione), `crates/yggdrasil-server/src/security/check.rs` (controllo 17), `crates/yggdrasil-server/src/services/phones.rs` e `crates/yggdrasil-server/src/provisioning/rest.rs` (vista del tenant)
- Create: `crates/yggdrasil-server/tests/tftp_api.rs` (Mongo), `crates/yggdrasil-telephony/tests/provisioning_dhcp.rs`
- Test: `crates/yggdrasil-server/tests/security_check.rs`, `phones_api.rs`, `crates/yggdrasil-telephony/tests/provisioning_store.rs`, `crates/yggdrasil-server/tests/backup_mongo.rs`

**Interfaces:**
- Consumes: Task 1 (valori DHCP, §3.2 del documento delle prove), Task 2 (tipi, documento, `TftpShared`, firme dei servizi).
- Produces:
  - `validate_tftp` vera (spec §9.1);
  - `services::tftp::{tftp_get, tftp_set}` con la vista della spec §12.1 (stato da `TftpShared`), salvataggio, invio sul `watch` e audit `tftp.settings.set` con l'oggetto della spec §16;
  - rotte `GET`/`PUT /platform/tftp` con `authenticate_platform_admin` e `require_client_addr`;
  - vista del tenant: `tftp_url` e `dhcp` (spec §12.2), mascherati senza `Phones: Scrittura`;
  - `dhcp_guide` vera con la tabella della spec §11 (`assumption` per riga, 43 solo come esempio TLV);
  - migrazione 17 come nei Valori;
  - controllo 17 «TFTP» con `CheckInput` che porta il documento, lo stato del listener, le reti fidate e i telefoni cifrati per tenant.

- [x] **Step 1: Scrivere i test falliti:** (`provisioning_dhcp.rs`) `dhcp_guide_values` (con e senza TFTP; Grandstream con il solo host; `assumption` come nella spec), `option_43_is_only_an_example` (nessun valore costruito dall'URL); (`tftp_api.rs`) `tftp_set_validates_port` (1023, 5060, 5061, 65536 → 422), `tftp_set_is_audited_and_notifies_listener`, `tftp_get_shows_listener_status`, `tenant_session_cannot_reach_platform_tftp`, `every_platform_route_requires_admin`; (`phones_api.rs`) `provisioning_view_has_tftp_url_and_dhcp`, `reader_sees_masked_token`, `tftp_url_null_when_off`; (`security_check.rs`) `tftp_check_ok_errors_and_warnings` (spento ok; listener in errore → errore; nessuna rete fidata, telefoni cifrati con TFTP acceso → avviso); (`provisioning_store.rs`) `migration_17_up_and_down`; (`backup_mongo.rs`) `every_collection_is_classified_exactly_once` verde senza modifiche.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_dhcp`, poi sotto lucchetto, una alla volta, `… -p yggdrasil-server --test tftp_api`, `--test phones_api`, `--test security_check`, `… -p yggdrasil-telephony --test provisioning_store`, `… -p yggdrasil-server --test backup_mongo`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** le suite dello Step 2, poi sotto lucchetto `--test public_routes` (nessuna rotta pubblica nuova). Atteso: PASS.
- [x] **Step 5: Commit** `feat: impostazioni del TFTP, guida DHCP e controllo 17`.

### Task 5: Pannello web (parallelo al Task 6)

**Files:**
- Modify: `crates/yggdrasil-ui/src/phones.rs` (sezioni «TFTP» e «Guida DHCP»), `crates/yggdrasil-ui/src/server/manage.rs` (`MANAGE_MESSAGES`), `crates/yggdrasil-ui/src/server/phones.rs` (viste e form di piattaforma e del tenant), `crates/yggdrasil-ui/src/pages/provisioning.rs` (scheda di piattaforma), `crates/yggdrasil-ui/src/pages/phones.rs` (Card «Rete locale» nella scheda «Impostazioni»), `crates/yggdrasil-server/src/ui_phones.rs`, `crates/yggdrasil-server/src/ui_auth.rs` (`UI_PAGES`, `UI_SERVER_FNS`)
- Test: nuovo `crates/yggdrasil-server/tests/ui_tftp.rs` (Mongo), `ui_phones.rs`, `ui_routes_declared.rs`, `crates/yggdrasil-ui/tests/no_raw_controls.rs`, `crates/yggdrasil-ui/tests/security_text.rs`

**Interfaces:**
- Consumes: Task 3 e 4 (servizi, viste, stato).
- Produces: in `yggdrasil_ui::phones` almeno `TAB_TFTP = "TFTP"`, `LAN_CARD_TITLE = "Rete locale"`, `DHCP_GUIDE_TITLE = "Guida DHCP"`, `TFTP_OFF_NOTE`, `TOKEN_IN_LAN_NOTE`, `MULTI_ADDRESS_NOTE`, `PORT_69_HELP` (nftables e iptables), `TO_VERIFY = "Da verificare"`, `fn listener_label(&ListenerStatusView) -> &'static str`, i messaggi dei 422 della spec. Tutti i messaggi che arrivano al browser in `MANAGE_MESSAGES`.

- [x] **Step 1: Scrivere e committare per primi** i testi di `yggdrasil-ui` e i tipi delle server function (commit `feat: testi condivisi del TFTP e della guida DHCP`): il Task 6 parte da qui.
- [x] **Step 2: Scrivere i test falliti:** (`ui_tftp.rs`) scheda «TFTP» 200 per l'amministratore e rifiutata per un utente del tenant; stato, errore del bind, guida della 69 e note; 422 mostrato; (`ui_phones.rs`) Card «Rete locale» con URL TFTP mascherato per `Lettura`, nota a TFTP spento e guida DHCP con le righe «Da verificare»; (`security_text.rs`) ogni testo nuovo in `MANAGE_MESSAGES`.
- [x] **Step 3: Eseguire** sotto lucchetto `… --test ui_tftp`, `--test ui_phones`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test ui_routes_declared`, `… -p yggdrasil-ui --test no_raw_controls` e `… -p yggdrasil-ui --test security_text`. Atteso: FAIL.
- [x] **Step 4: Implementare** con Tabs, Card, Switch, Input, Badge, Table, Button, Alert e toast Sonner (spec §14), a tutta larghezza.
- [x] **Step 5: Eseguire i test.** Atteso: PASS. Screenshot chiaro e scuro a 1440 e a 390 della scheda «TFTP» (in ascolto, con errore) e della Card «Rete locale»; guardati, correggere quello che si taglia o esce dalla scheda.
- [x] **Step 6: Commit** `feat: TFTP e guida DHCP nel pannello`.

### Task 6: TUI (parallelo al Task 5, dopo il suo Step 1)

**Files:**
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `crates/yggdrasil-tui/src/ui/provisioning.rs`, `crates/yggdrasil-tui/src/ui/mod.rs`, `crates/yggdrasil-server/src/tui_channel/phones.rs` (operazioni di piattaforma e vista del tenant), `crates/yggdrasil-server/src/tui_channel/dispatch.rs`
- Create: `crates/yggdrasil-tui/tests/render_tftp.rs`
- Test: `crates/yggdrasil-tui/tests/render_tftp.rs`, `render_phones.rs`, `crates/yggdrasil-server/tests/tui_channel.rs` (Mongo)

**Interfaces:**
- Consumes: Task 3 e 4 (servizi), Task 5 Step 1 (testi).
- Produces: `Op::TftpGet`, `Op::TftpSet { enabled, port }` con nomi `tftp_get`, `tftp_set` in `Op::name`, solo con la sessione di piattaforma; campi `tftp_url` e `dhcp` nella vista esistente del provisioning del tenant.

- [x] **Step 1: Scrivere i test falliti:** render della sezione TFTP (in ascolto, spento, errore) e della guida DHCP nella vista del tenant (righe «Da verificare»); in `tui_channel.rs` le due operazioni con gli stessi codici e messaggi della REST, rifiutate per una sessione del tenant, e `tftp_get` con il JSON che usa la prova.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-tui --test render_tftp`, poi sotto lucchetto `… -p yggdrasil-server --test tui_channel`. Atteso: FAIL.
- [x] **Step 3: Implementare** con i testi di `yggdrasil-ui`.
- [x] **Step 4: Eseguire i test,** più `… -p yggdrasil-tui --test render_phones`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: TFTP e guida DHCP nella TUI`.

### Task 7: Prova end-to-end 16s e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16s` dopo la 16r, prima della «16p (seguito)»), `packaging/test/sipp/Dockerfile` (`tftp-hpa` e `curl` di Debian 12 se mancano), `packaging/test/sipp/run.sh` (comandi `tftp-get` con `tftp-hpa`, `curl` e lo script python3), `packaging/install-test.sh` (`--cap-add NET_ADMIN` al solo container del sistema in prova, per la regola nftables del caso 12; `busybox-extras` dove serve il `tftp` di busybox su Alpine), `README.md`, `packaging/README.md`, `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`
- Create: `packaging/test/sipp/tftpclient.py` (opzioni, opzione sconosciuta, WRQ, TID sbagliato)

**Interfaces:**
- Consumes: tutto.
- Produces: la sezione 16s con i 17 casi della spec §20, riuso della configurazione `direct_tls`, della CA e di `prov-ca`/`prov-get` della 16o; interni 188-189 e tre telefoni propri (numeri e MAC verificati liberi rispetto a 16o-16r), ripuliti a fine sezione insieme a firmware di prova, tabella `inet ygg_tftp`, TFTP e TLS di piattaforma.

- [x] **Step 1: Scrivere la sezione 16s**: preparazione (interni, telefoni, SHA-256 dei file in HTTPS, firmware finto da 3 MiB, reti fidate) e i 17 casi; il caso 2 controlla `CapEff` del servizio e che unità, script e `pjsip.conf` non cambino; il caso 12 crea e toglie la tabella `inet ygg_tftp` (hook `prerouting`, priority `dstnat`, `udp dport 69 redirect to :6969`) con il `NET_ADMIN` del container.
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0, 16o-16s verdi.
- [x] **Step 4: Lo stesso su `alpine-3.22`.** Atteso: exit 0, 16o-16s verdi. Verificato il 2026-12-08 dal giro completo su alpine-3.22 del pezzo 6 (3749 verifiche, 16a-16t verdi).
- [x] **Step 5: Eseguire i test per crate e per suite, uno alla volta** (mai l'intera workspace), più clippy e fmt. Atteso: 0 falliti, nessun container rimasto, nessun `.snap` esistente modificato.
- [x] **Step 6: Aggiornare README, `packaging/README.md`, roadmap, JOURNAL e STATE** con esiti, numero di verifiche per sistema, limiti reali (nessun telefono fisico; valori DHCP con `assumption` da confermare su hardware; host con più indirizzi), il Plug-and-Play nel backlog della Fase 11 con il motivo e la strada senza patch (spec §1), e i Ruling di questo piano.
- [x] **Step 7: Commit** `test: prova end-to-end del TFTP e della guida DHCP`.

---

## Decisione dell'utente

- 2026-12-07: il Plug-and-Play SIP multicast passa al backlog della Fase 11; il pezzo 5 tiene il TFTP integrato e la guida DHCP; Asterisk non cambia (spec §1, prove del Task 1 §2). Il Task 4 del piano precedente (Plug-and-Play) è tolto e i task successivi sono rinumerati.

## Ruling del piano

1. Ruling: il Task 2 sposta `decide` in `provisioning/fetch.rs` con `Channel` e scrive il passo del canale sicuro per il TFTP — è la parte che tocca la rotta pubblica, e farla prima con le suite esistenti invariate isola il rischio prima del parallelo — costo: il Task 2 è più lungo di un task di soli contratti.
2. Ruling: `load_tftp`/`save_tftp` e `split_tftp_name` veri nel Task 2, la validazione della porta nel Task 4 — il Task 3 ne ha bisogno per girare, e sono poche righe — costo: i test della validazione arrivano solo nel Task 4.
3. Ruling: il server TFTP con indirizzo e tempi sostituibili — i test girano su `127.0.0.1` con porte effimere e tempi brevi, così due agenti in parallelo non si contendono porte — costo: la porta 69 e i client reali si provano solo nella 16s (e nel Task 1).
4. Ruling: suite nuove (`tftp_server`, `tftp_api`, `provisioning_dhcp`, `ui_tftp`, `render_tftp`) invece di allargare quelle esistenti — i task paralleli non toccano lo stesso file e le asserzioni esistenti restano la prova della compatibilità — costo: cinque file di test in più.
5. Ruling: server (Task 3) e piattaforma (Task 4) separati per file — `tftp/proto.rs` e `tftp/server.rs` contro servizi, REST, controlli e guida — il merge resta meccanico — costo: `tftp/mod.rs` resta fermo dopo il Task 2, quindi una mancanza scoperta dopo richiede un piccolo commit di contratto.
6. Ruling: la 16s gira dopo la 16r dentro la `direct_tls` della 16o, con interni 188-189 e telefoni propri, e `NET_ADMIN` solo al container del sistema in prova — riusa CA, certificato, TLS di piattaforma e strumenti, e prova davvero il reindirizzamento della 69 — costo: la 16s dipende dalla 16o e dalla 16r, e il container ha una capability che il servizio non ha.
7. Ruling: prima del Task 2 il branch si riallinea su `develop` con il pezzo 4 unito — il TFTP usa `needs_secure_channel()` e la regola del canale sicuro del pezzo 4 — costo: il piano aspetta il merge del pezzo 4.
8. Ruling: nessuna ondata finale di revisione pianificata in anticipo — si aggiunge come Task 8 solo se la revisione finale trova problemi, come nei pezzi 3 e 4 — costo nullo.
