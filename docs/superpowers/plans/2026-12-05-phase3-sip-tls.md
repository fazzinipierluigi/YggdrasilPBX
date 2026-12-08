# SIP su TLS e SRTP (Fase 3, pezzo 4) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** trasporto SIP TLS su 5061 con il certificato del pannello o uno dedicato (`[sip_tls]` in `config.toml`), validato e ricaricato al rinnovo senza riavviare il servizio; cifratura per interno (`nessuna`, `preferita`, `obbligatoria`) con SRTP SDES; generatori dei sei produttori con TLS, porta 5061 e SRTP sulle linee cifrate; nessuna configurazione cifrata servita in HTTP; ACL, «Reti ammesse» e rilevamento anche su TLS; trunk TLS facoltativo; controllo 16 di `check-security`; REST, web, TUI e audit; prova end-to-end 16r.

**Architecture:**
- **Dominio** in `crates/yggdrasil-telephony/src/`: file nuovo `sip_tls.rs` (tipi, costanti, `platform_config/sip_tls`, riferimenti per tenant, archivio delle CA); `config_gen.rs` e `config_gen_security.rs` (trasporto, endpoint, guardia, trunk, degrado); `extension.rs`, `trunk.rs`, `migrations.rs` (16); `provisioning/catalog.rs` (`Transport::Tls`, `secure_sip`), `provisioning/model.rs` (linea effettiva, `needs_secure_channel`, `RefusedReason`), sei generatori, `provisioning/custom.rs` (variabili).
- **Server** in `crates/yggdrasil-server/src/`: modulo nuovo `sip_tls/` (`mod.rs` con `SipTlsShared`, `source.rs`, `pair.rs` validazione, `install.rs`, `watch.rs`, `rest.rs` di piattaforma); `config.rs` (`[sip_tls]`), `serve.rs` (ricarica HTTPS), `security/check.rs` (controllo 16), `services/extensions.rs`, `services/trunks.rs`, `services/phones.rs`, `provisioning/profile.rs`, `provisioning/http.rs`.
- **UI e TUI** sul modello dei pezzi precedenti: testi in `crates/yggdrasil-ui/src/security.rs` e `crates/yggdrasil-ui/src/phones.rs`.

**Tech Stack:** Rust (Axum 0.8, `axum-server` con `tls-rustls`, rustls 0.23, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `x509-parser` 0.18.1 (nuova dipendenza diretta del server), Asterisk 22.11 (`res_pjsip` TLS, `res_srtp`), `insta`, SIPp 3.6.1, python3 e openssl nei container della prova.

**Spec:** `docs/superpowers/specs/2026-12-05-phase3-sip-tls-design.md` (autorità). Se l'esecutore la sposta, aggiorna questo riferimento nello stesso commit.

## Global Constraints

- **Git**
  - Branch `feat/phase3-sip-tls` da `develop` (`794d0bf`); spec e piano sono i primi commit.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON come nella spec (`nessuna`, `preferita`, `obbligatoria`, `udp`, `tcp`, `tls`, `off`, `optional`, `mandatory`, `panel`, `dedicated`, `cifrato_rifiutato_in_chiaro`, `certificato_non_copre_host`).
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
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC e `install.sh` non cambiano. Se il Task 1 trova che serve una build nuova di Asterisk (niente `res_srtp` o niente TLS nell'artefatto) o una capability, ci si ferma e si chiede.
- **Segreti:**
  - Chiave privata (sorgente e copia), password SIP e token di provisioning mai in log, audit, eventi di sicurezza, risposte REST, HTML né backup.
  - `Debug` scritto a mano dal primo commit su `SipTlsPair` (lunghezza del PEM della chiave, mai il testo) e su ogni tipo che lo contiene; test `…_debug_hides_key` con `{:?}` e `{:#?}`.
  - Messaggi d'errore della validazione senza contenuto dei file.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Testi condivisi fra web e TUI nel crate `yggdrasil-ui`; ogni messaggio che arriva al browser in `MANAGE_MESSAGES` (`crates/yggdrasil-ui/src/server/manage.rs`). Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Compatibilità:** con il TLS spento e nessuna cifratura, `pjsip.conf`, `extensions.conf` e i file dei telefoni restano identici. Gli snapshot `insta` esistenti (`crates/yggdrasil-telephony/tests/snapshots/*.snap`) e le asserzioni esistenti di `config_gen.rs`/`config_gen_security.rs` non cambiano in nessun task: un `.snap` esistente modificato è un errore, non un aggiornamento da accettare.
- **Valori**

  | Voce | Valore |
  |---|---|
  | trasporto | `[transport-tls]`, `protocol = tls`, `bind = 0.0.0.0:5061`, `verify_client = no`, `verify_server = yes`, `allow_reload = yes`, `method` dal Task 1 |
  | archivio delle CA | primo esistente fra `/etc/ssl/certs/ca-certificates.crt`, `/etc/pki/tls/certs/ca-bundle.crt`, `/etc/ssl/cert.pem`, `/etc/ssl/ca-bundle.pem` |
  | file installati | `<config_dir>/tls/` (`0700`), `sip-<short>.crt` e `sip-<short>.key` (`0600`); `short` = prime 16 cifre esadecimali dello SHA-256 del DER del foglio; tenute la coppia attiva e la precedente |
  | controllo delle sorgenti | all'avvio, ogni 10 minuti, all'accensione, con «Ricarica ora»; sorgenti al massimo 1 MiB |
  | `config.toml` | `[sip_tls] cert_path, key_path` (entrambi o nessuno, `deny_unknown_fields`) |
  | documento nuovo | controllo `platform_config/_id: "sip_tls"` (`enabled`, `updated_at`, `updated_by`, `active`, `last_error`) |
  | campi nuovi | interni `encryption`; trunk `transport` (`udp`\|`tls`) ed `encryption`; telefoni `transport: "tls"`; `RefusedFetch.reason` |
  | migrazioni | tenant 16 (valori predefiniti; down toglie i campi e riporta `tls` a `udp` sui telefoni); nessuna del controllo |
  | porta | `SIP_TLS_PORT = 5061` |
  | REST di piattaforma | `GET`/`PUT /platform/sip-tls`, `POST /platform/sip-tls/reload` |
  | ACL | moduli esistenti (`Extensions`, `Trunks`, `Phones`); seed invariato (versione 7) |
  | audit | piattaforma `sip_tls.enable`, `sip_tls.disable`, `sip_tls.reload`, `sip_tls.cert_changed` |
  | avvisi del telefono | `cifrato_rifiutato_in_chiaro`, `certificato_non_copre_host` |
  | risposta in chiaro | 403 «Configurazione cifrata: solo in HTTPS» (`SECURE_CONFIG_REFUSED`), senza evento né limitatore |
  | `check-security` | controllo 16 «SIP cifrato», errori e avvisi della spec §19; scadenza in avviso a 21 giorni |
  | prova | sezione `16r` di `packaging/test/in-container-test.sh`, dopo la pulizia della 16q e prima della «16p (seguito)», su debian-12 e alpine-3.22 |

## Ordine e parallelismo (nota per l'esecutore)

- Il **Task 1** è il cancello: le sue risposte fissano ricarica o riavvio (Task 3 e 6), obbligo del trasporto e guardia (Task 3), chiavi dei produttori e `secure_sip` (Task 4), strumenti della prova (Task 10). Se trova l'artefatto di Asterisk senza TLS o SRTP, ci si ferma e si chiede.
- Il **Task 2** (contratti: tipi, campi con `serde(default)`, stub, lettura e scrittura di `platform_config/sip_tls`, sezione `[sip_tls]`, `SipTlsShared` in `AppState`, `Transport::Tls` nei `match`) viene da solo.
- Dopo il Task 2, **in parallelo** in worktree separati:
  - **Task 3** (configurazione di Asterisk) — suite di `config_gen` con Mongo, sotto lucchetto;
  - **Task 4** (generatori e regola del canale sicuro) — puro;
  - **Task 5** (archivio, validazioni, migrazione 16, riferimenti) — Mongo, sotto lucchetto.
  Ognuno tocca solo i file del suo blocco. `sip_tls.rs` del dominio, `main.rs`, `tenant.rs` (`AppState`) e `config.rs` li scrive il Task 2: gli altri non li modificano, salvo le funzioni assegnate nel loro blocco.
- Dopo i Task 3-5, **in parallelo**:
  - **Task 6** (gestore del certificato, piattaforma, controllo 16) — tocca solo `sip_tls/`, `serve.rs`, `security/`, `asterisk-build/`;
  - **Task 7** (lato tenant: servizi, profilo, rotta di provisioning, REST) — tocca solo `services/{extensions,trunks,phones}.rs`, `provisioning/{profile,http,rest}.rs` e le rotte REST esistenti di interni e trunk.
  Le loro suite Mongo girano una alla volta, sotto lucchetto.
- Il **Task 8** (web) e il **Task 9** (TUI) dopo i Task 6 e 7, **in parallelo**. Il Task 8 scrive e committa per primi i testi condivisi e i tipi delle server function (Step 1); il Task 9 parte da quel commit.
- Il **Task 10** (prova end-to-end e documenti) alla fine, da solo.

## Review Focus

1. **Configurazione cifrata in chiaro**: con `allow_plain_http`, IP fidato e un telefono con una linea `preferita` o `obbligatoria` (o trasporto `tls`), atteso 403 «Configurazione cifrata: solo in HTTPS» per `<mac>.cfg`, per il secondo file Poly e con un file personalizzato; mai 200; nessun evento `prov_scan`; file comuni ancora 200. Test nel Task 4 (`needs_secure_channel_rules`) e nel Task 7 (`secure_config_is_never_served_plain`).
2. **Interno «obbligatoria» in chiaro**: atteso nessun endpoint senza `media_encryption = sdes` e senza la guardia (o l'opzione nativa del Task 1); con il TLS spento l'interno è chiuso (senza `auth`/`aors`), mai aperto in chiaro. Test nel Task 3 (`required_extension_is_never_plain`, `degraded_generation_closes_required`), prova reale nel caso 4 della 16r.
3. **Rinnovo rotto**: chiave di un altro certificato, certificato scaduto, PEM troncato, file illeggibile, file da 2 MiB; atteso 422 o `last_error`, coppia installata e `pjsip.conf` invariati, nessun contenuto dei file nei messaggi. Test nel Task 6 (`bad_pairs_never_replace_the_active_one`).
4. **Chiave privata**: atteso nessuna riga del PEM della chiave in log, audit, REST, HTML, eventi, backup; copia `0600` in `tls/` `0700`. Test nel Task 6 (`key_never_leaves_tls_dir`, `sip_tls_pair_debug_hides_key`) e caso 20 della 16r.
5. **Stato incoerente**: spegnere il TLS con interni, telefoni o trunk cifrati → 409 con i conteggi per tenant; `PUT` di interno, trunk o telefono senza i campi nuovi li tiene; ripristino di un tenant cifrato con il TLS spento → avviso, degrado, errore nel controllo 16. Test nel Task 5 (`references_cover_every_tenant`), nel Task 6 (`disable_with_references_is_409`) e nel Task 7 (`put_without_encryption_keeps_it`).

---

### Task 1: Prove preliminari (cancello del piano)

**Files:**
- Create: `docs/progress/tasks/2026-12-05-prova-sip-tls.md`
- Create: `packaging/test/sipp/spike-tls/` (sul modello di `packaging/test/sipp/spike-security/`: `pjsip.conf`, `extensions.conf`, script della prova, certificati generati al volo con openssl, mai committati)
- Create: `crates/yggdrasil-telephony/tests/fixtures/provisioning/tls/` (un esempio registrato o composto per produttore: `yealink-t54w-tls.cfg`, `snom-d785-tls.xml`, `grandstream-grp2614-tls.xml`, `fanvil-x4u-tls.xml`, `poly-vvx450-tls.cfg`, `gigaset-n870-tls.xml`)

Domande della spec §22, ognuna con l'evidenza (fonte, comando, uscita) nel documento; dove la documentazione tace, **[ASSUNZIONE]**, e i fixture composti a mano lo dicono nel commento in testa.

- [x] **Step 1: Asterisk 22.11 della release** in un container: `res_srtp` e TLS presenti (`module show like srtp`, `pjsip show transports`); `method` per TLS 1.2 minimo; `verify_server` e nome dell'host; ricarica con `allow_reload = yes` e nome dei file che cambia (certificato nuovo presentato? chiamate UDP/TCP in corso e registrazioni TLS?); aggiunta e rimozione di `[transport-tls]` con una ricarica.
- [x] **Step 2: Obbligo e SRTP** sullo stesso container: opzione nativa contro REGISTER/INVITE fuori da TLS; `CHANNEL(pjsip,secure)` e il pattern della guardia (`*`, `#`, `+`); chiamata verso un endpoint `transport = transport-tls` registrato su UDP; `media_encryption = sdes` non ottimistico senza crypto (488?) e su UDP; `media_encryption_optimistic = yes` in entrata e in uscita.
- [x] **Step 3: ACL e rilevamento su 5061**: `[ygg-firewall]` (blocco e «solo fidate») e righe dell'endpoint; riga vera di `security.log` con `RemoteAddress` TLS, copiata nel documento per il test del Task 6.
- [x] **Step 4: Produttori** (spec §10.2, con i fixture): chiavi di trasporto, porta e SRTP; SRTP per linea o per telefono; verifica del certificato del server predefinita e chiave per attivarla; modelli del catalogo senza TLS o SRTP. **Strumenti della prova**: TLS e SRTP in SIPp 3.6.1 di Debian 12 (`sipp -v`, `-t l1`), altrimenti telefono python3 con `ssl` e, per l'SRTP, `python3-pylibsrtp` o il limite dichiarato. **Rust**: `x509-parser` 0.18.1 (data di pubblicazione, feature minime), confronto chiave-certificato, `RustlsConfig::reload_from_pem_file`.
- [x] **Step 5: Vincoli e commit.** In fondo al documento «Vincoli per i task successivi» con ogni contraddizione rispetto a spec e piano, la correzione e il task che la applica (in particolare: ricarica o riavvio, guardia o opzione nativa, `secure_sip`, strumento SRTP). Se l'artefatto di Asterisk non ha TLS o SRTP: fermarsi e chiedere. Commit `test: prove preliminari del SIP su TLS e SRTP`.

### Task 2: Contratti — tipi, campi, stub e cablaggio

**Files:**
- Create: `crates/yggdrasil-telephony/src/sip_tls.rs`, `crates/yggdrasil-server/src/sip_tls/mod.rs` (con `source.rs`, `pair.rs`, `install.rs`, `watch.rs`, `rest.rs` vuoti di comportamento)
- Modify: `crates/yggdrasil-telephony/src/lib.rs`, `extension.rs` (`encryption`), `trunk.rs` (`transport`, `encryption`), `provisioning/catalog.rs` (`Transport::Tls`, `ModelInfo.secure_sip = true` ovunque), `provisioning/model.rs` (`LineAccount.port`, `LineAccount.srtp`, `RefusedFetch.reason`), i sei generatori (solo i rami `Transport::Tls` con il valore del Task 1; nessuna uscita diversa per `udp`/`tcp`), `crates/yggdrasil-server/src/config.rs` (`[sip_tls]`), `tenant.rs` (`AppState.sip_tls`), `main.rs` (costruzione di `SipTlsShared`, nessun task avviato), `provisioning/profile.rs` (`port: SIP_PORT`, `srtp: Srtp::Off`)
- Test: unitari in `sip_tls.rs`, `config.rs`, `catalog.rs`, `model.rs`; `crates/yggdrasil-server/tests/config.rs`; le suite dei produttori (solo costruttori dei profili; snapshot invariati)

**Interfaces:**
- Consumes: Task 1 (vincoli, valori di trasporto TLS dei produttori).
- Produces (in `yggdrasil_telephony::sip_tls`):
  - `pub const SIP_TLS_PORT: u16 = 5061;` `pub const PLATFORM_SIP_TLS_ID: &str = "sip_tls";` `pub const TLS_DIR: &str = "tls";` `pub const CA_BUNDLES: [&str; 4]`;
  - `enum Encryption { Nessuna, Preferita, Obbligatoria }` (serde minuscolo, `Default = Nessuna`), `fn requires_tls(self) -> bool`; `enum Srtp { Off, Optional, Mandatory }` e `impl From<Encryption> for Srtp`; `enum TrunkTransport { Udp, Tls }`;
  - `struct ActiveCert { fingerprint, short, source: CertSource, subject, issuer, sans: Vec<String>, not_before, not_after, installed_at }`, `enum CertSource { Panel, Dedicated }`, `struct SipTlsError { at, message }`, `struct SipTlsConfig { enabled, updated_at, updated_by, active: Option<ActiveCert>, last_error: Option<SipTlsError> }` (assente = `Default`, spento);
  - `async fn load_sip_tls(control) -> Result<SipTlsConfig, TelephonyError>` e `async fn save_sip_tls(control, &SipTlsConfig)` (implementazione vera, piccola);
  - `fn cert_file_names(short) -> (String, String)`; `fn find_ca_bundle(root: &Path) -> Option<PathBuf>` (con radice sostituibile nei test);
  - `struct TenantTlsUse { tenant, extensions: u32, phones: u32, trunks: u32 }` e `async fn tls_references(mongo) -> Result<Vec<TenantTlsUse>, _>` (stub: vuoto, Task 5).
- Produces (dominio, altri file): `Extension.encryption: Encryption`; `Trunk.transport: TrunkTransport`, `Trunk.encryption: Encryption`; `PhoneProfile::needs_secure_channel(&self) -> bool` (stub `false`, Task 4); `enum RefusedReason { PlainHttp, SecureConfigOverHttp }`.
- Produces (server):
  - `config.rs`: `SipTlsSection { cert_path, key_path }` in `ServerConfig` (`Option`), errore se manca uno dei due;
  - `sip_tls::SipTlsShared { source: Option<SourcePaths>, check_lock: tokio::sync::Mutex<()>, interval: Duration, last_seen: Mutex<Option<SourceStamp>>, https: Option<RustlsConfig> }` con `Default` a mano; `enum SourcePaths { Panel { cert, key }, Dedicated { cert, key } }` e `fn resolve_source(&ServerConfig) -> Option<SourcePaths>` (vera);
  - `sip_tls::pair`: `struct SipTlsPair { cert_pem: String, key_pem: String }` con `Debug` a mano; `fn validate(pair, now) -> Result<ActiveCertInfo, PairError>` (stub: errore);
  - `sip_tls::install::install(config_dir, pair, info) -> io::Result<String>` (stub), `sip_tls::watch::check_now(state) -> Result<CheckOutcome, PairError>` (stub), `sip_tls::rest::platform_router()` (stub, nessuna rotta).

- [x] **Step 1: Scrivere i test falliti:** `encryption_serde_values` (`"nessuna"`, `"preferita"`, `"obbligatoria"`; assente → `Nessuna`), `srtp_from_encryption`, `trunk_transport_serde`, `transport_tls_serde`, `cert_file_names_rules`, `find_ca_bundle_order` (radice temporanea), `sip_tls_config_absent_is_disabled`; `config_sip_tls_needs_both_paths` e `config_sip_tls_unknown_field_is_error`; `resolve_source_order` (dedicato batte pannello; `behind_proxy` senza sezione → `None`); `sip_tls_pair_debug_hides_key`; `refused_fetch_without_reason_reads_as_none`; `extension_and_trunk_documents_without_new_fields_read_defaults`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib`, poi `… -p yggdrasil-server --lib sip_tls`, poi `… -p yggdrasil-server --test config`. Atteso: FAIL.
- [x] **Step 3: Implementare** tipi, stub e cablaggio (spec §7, §8.1). Nessun comportamento visibile cambia.
- [x] **Step 4: Eseguire** lo Step 2, poi una alla volta `… -p yggdrasil-telephony --test provisioning_files` e le sei suite dei produttori, poi sotto lucchetto `… -p yggdrasil-telephony --test config_gen` e `… --test config_gen_security`. Atteso: PASS e `git status` senza `.snap` modificati.
- [x] **Step 5: Commit** `feat: contratti del SIP su TLS e SRTP`.

### Task 3: Configurazione di Asterisk (parallelo ai Task 4 e 5)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs` (`pjsip_header`, `pjsip_extension`, `pjsip_trunk`, `ExtensionPlan`, context di guardia, lettura di `load_sip_tls` e dei file in `<config_dir>/tls/`), `crates/yggdrasil-telephony/src/config_gen_security.rs` (solo se il Task 1 chiede righe ACL diverse per TLS)
- Create: `crates/yggdrasil-telephony/tests/config_gen_tls.rs` (Mongo)

**Interfaces:**
- Consumes: Task 1 (`method`, ricarica, guardia o opzione nativa, comportamento SDES), Task 2 (tipi, `load_sip_tls`, `cert_file_names`, `find_ca_bundle`).
- Produces:
  - `fn tls_transport(active: &ActiveCert, config_dir: &Path, ca_bundle: Option<&Path>) -> String` (sezione della spec §8.5), scritta solo con `enabled`, `active` e i due file presenti;
  - endpoint degli interni secondo la spec §9.2 e §9.3; context `tenant-{slug}-secure` scritto solo se il tenant ha almeno un interno `obbligatoria` (e solo se il Task 1 non ha trovato l'opzione nativa);
  - trunk TLS secondo la spec §12 (registration, aor, endpoint);
  - degrado della spec §9.4 e §12 con un `warn` per tenant, senza segreti né numeri di interno nel log;
  - `pub struct TlsGenerationStats { required_closed: usize, preferred_downgraded: usize, trunks_skipped: usize }` letta dal controllo 16 (come `last_acl_bans_dropped`).

- [x] **Step 1: Scrivere i test falliti** (`config_gen_tls.rs`): `tls_off_config_is_unchanged` (stesso testo di oggi per un tenant con interni e trunk), `tls_transport_section` (porta, file con l'impronta, `verify_server`, `ca_list_file` presente o assente), `no_transport_without_installed_files`, `preferred_extension_is_optimistic_sdes`, `required_extension_is_never_plain` (Review Focus 2: `media_encryption = sdes` senza ottimismo, `transport = transport-tls`, guardia o opzione nativa), `guard_keeps_class_and_desk_contexts` (classe di servizio e postazione dietro la guardia; `*`, `#`, `+`), `degraded_generation_closes_required` (Review Focus 2: TLS spento → interno senza `auth`/`aors`, `preferita` scritta come `nessuna`), `tls_trunk_sections` (registration e trunk `ip`), `tls_trunk_skipped_without_ca_bundle_or_tls`, `acl_lines_unchanged_for_tls` (stesse righe `deny`/`permit` con e senza TLS), `encryption_lines_never_contain_secrets`.
- [x] **Step 2: Eseguire** sotto lucchetto `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock /home/gigi/Scrivania/Projects/YggdrasilPBX/target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-telephony --test config_gen_tls`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** lo Step 2, poi sotto lucchetto, una alla volta, `--test config_gen`, `--test config_gen_security`, `--test blf_context`, `--test call_apps_dialplan`. Atteso: PASS, asserzioni esistenti invariate.
- [x] **Step 5: Commit** `feat: trasporto TLS e cifratura nella configurazione di Asterisk`.

### Task 4: Generatori dei telefoni e regola del canale sicuro (parallelo ai Task 3 e 5)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/provisioning/yealink.rs`, `snom.rs`, `grandstream.rs`, `fanvil.rs`, `poly.rs`, `gigaset.rs`, `catalog.rs` (`secure_sip = false` sui modelli del Task 1), `model.rs` (`needs_secure_channel`, `fn effective_line(...)`), `custom.rs` (variabili `lines[i].port` e `lines[i].srtp`)
- Create: `crates/yggdrasil-telephony/tests/provisioning_tls.rs` (snapshot `provisioning_tls__*.snap`)

**Interfaces:**
- Consumes: Task 1 (chiavi, fixture, SRTP per linea o per telefono, verifica del certificato, `secure_sip`), Task 2 (`LineAccount.port`, `LineAccount.srtp`, `Transport::Tls`).
- Produces:
  - `pub fn effective_line(phone_transport: Transport, encryption: Encryption) -> (Transport, u16, Srtp)` (spec §10.1), usata dal Task 7;
  - `PhoneProfile::needs_secure_channel()` vera (spec §11);
  - chiavi della spec §10.2 corrette dal Task 1 per ogni produttore, con la regola della linea più stretta dove il valore è per telefono; nessuna chiave che disattiva la verifica del certificato;
  - con tutte le linee `udp`/`tcp` e `Srtp::Off`, uscita identica byte per byte.

- [x] **Step 1: Scrivere i test falliti** (`provisioning_tls.rs`): snapshot `yealink_t54w_tls_mandatory`, `snom_d785_tls_optional`, `grandstream_grp2614_tls`, `fanvil_x4u_tls`, `poly_vvx450_tls_two_lines` (una linea cifrata e una no), `gigaset_n870_tls_strictest`; `plain_output_is_unchanged` (ogni produttore, profilo senza TLS uguale al file di oggi); `matches_task1_examples`; `never_disables_certificate_check` (nessuna delle chiavi elencate dal Task 1); `effective_line_rules`; `needs_secure_channel_rules` (Review Focus 1: `tls` da solo, SRTP da solo, nessuno); `custom_template_sees_port_and_srtp`; `secure_sip_models` (i modelli del Task 1).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_tls`. Atteso: FAIL.
- [x] **Step 3: Implementare.** Accettare i nuovi snapshot con `cargo insta review` solo dopo averli letti; nessun `.snap` esistente cambia.
- [x] **Step 4: Eseguire** lo Step 2, poi una alla volta `--test provisioning_files`, le sei suite dei produttori, `--test provisioning_custom`, `--test provisioning_firmware` e `-p yggdrasil-telephony --lib provisioning`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: TLS e SRTP nei file dei telefoni`.

### Task 5: Archivio, validazioni e migrazione 16 (parallelo ai Task 3 e 4)

**Files:**
- Modify: `crates/yggdrasil-telephony/src/sip_tls.rs` (solo `tls_references`), `extension.rs` (validazione di `encryption` e input con «assente = tiene»), `trunk.rs` (idem per `transport`/`encryption`, porta proposta), `provisioning/store.rs` (trasporto `tls`, `last_refused` con motivo), `migrations.rs` (versione 16)
- Test: `crates/yggdrasil-telephony/tests/extension.rs`, `trunk.rs`, `provisioning_store.rs` (Mongo), nuovo `crates/yggdrasil-telephony/tests/sip_tls_store.rs` (Mongo), `crates/yggdrasil-server/tests/backup_mongo.rs`

**Interfaces:**
- Consumes: Task 2 (tipi e firme).
- Produces:
  - `fn check_encryption(encryption, tls_enabled: bool, phones_without_tls: &[Mac]) -> Result<(), TelephonyError>` (422 della spec §9.4); `fn check_trunk_tls(transport, encryption, tls_enabled) -> Result<(), _>` (spec §12); `fn check_phone_transport(model, transport, line_encryptions, tls_enabled) -> Result<(), _>` (spec §10.1);
  - input di interni, trunk e telefoni con i campi nuovi `Option` (assente = valore salvato);
  - `tls_references` vera: per ogni tenant attivo o sospeso, conteggi di interni cifrati, telefoni `tls` e trunk `tls`;
  - `store::record_refused(db, mac, ip, reason, now)` con il motivo;
  - migrazione 16 come nei Valori.

- [x] **Step 1: Scrivere i test falliti:** (`sip_tls_store.rs`) `load_save_round_trip`, `references_cover_every_tenant` (Review Focus 5: due tenant, uno sospeso), `references_empty_when_unused`; (`extension.rs`) `encryption_needs_tls`, `encryption_refused_for_phone_without_secure_sip`, `input_without_encryption_keeps_it`; (`trunk.rs`) `tls_trunk_needs_platform_tls`, `encryption_needs_tls_transport`, `input_without_transport_keeps_it`; (`provisioning_store.rs`) `phone_tls_transport_round_trip`, `refused_reason_is_recorded`, `migration_16_up_and_down` (anche un telefono `tls` riportato a `udp`); (`backup_mongo.rs`) `every_collection_is_classified_exactly_once` verde senza modifiche.
- [x] **Step 2: Eseguire**, una alla volta e sotto lucchetto, `… -p yggdrasil-telephony --test sip_tls_store`, `--test extension`, `--test trunk`, `--test provisioning_store`, `… -p yggdrasil-server --test backup_mongo`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** le suite dello Step 2. Atteso: PASS.
- [x] **Step 5: Commit** `feat: cifratura di interni, trunk e telefoni nell'archivio`.

### Task 6: Gestore del certificato, piattaforma e controllo 16 (parallelo al Task 7)

**Files:**
- Modify: `crates/yggdrasil-server/src/sip_tls/{pair,install,watch,rest,mod}.rs`, `crates/yggdrasil-server/src/serve.rs` (`RustlsConfig` condiviso con `SipTlsShared.https`), `crates/yggdrasil-server/src/main.rs` (solo l'avvio del task di `watch` e la rotta di piattaforma, nelle righe preparate dal Task 2), `crates/yggdrasil-server/src/security/check.rs` (controllo 16), `crates/yggdrasil-server/src/security/seclog.rs` (solo il test della riga TLS), `crates/yggdrasil-server/src/services/platform_audit.rs` (azioni) se le azioni sono enumerate lì, `crates/yggdrasil-server/Cargo.toml` e `Cargo.toml` (`x509-parser = "0.18.1"`), `asterisk-build/container-build.sh` (`res_srtp` in `REQUIRED_MODULES`), `crates/yggdrasil-server/src/backup/ops.rs` (solo l'avviso del ripristino, spec §7.6)
- Create: `crates/yggdrasil-server/tests/sip_tls_api.rs` (Mongo)
- Test: `crates/yggdrasil-server/tests/sip_tls_api.rs`, `crates/yggdrasil-server/tests/security_check.rs`, `crates/yggdrasil-server/tests/backup_api.rs`, `crates/yggdrasil-server/tests/serve.rs`, unitari in `sip_tls/pair.rs` e `security/seclog.rs`

**Interfaces:**
- Consumes: Task 1 (ricarica o riavvio, confronto chiave-certificato, riga del `security.log`), Task 2 (contratti), Task 3 (generazione e `TlsGenerationStats`), Task 5 (`tls_references`).
- Produces:
  - `pair::validate` vero (spec §8.2, con `x509-parser`); `install::install` (scrittura atomica, permessi, pulizia oltre la coppia precedente); `watch::check_now` (spec §8.3: confronto delle sorgenti, validazione, installazione, `save_sip_tls`, `regenerate_and_reload` o riavvio secondo il Task 1, ricarica HTTPS, audit `sip_tls.cert_changed`); `watch::spawn(state, shutdown)` con l'intervallo di `SipTlsShared`;
  - servizio di piattaforma `services::sip_tls::{status, set_enabled, reload}` con la vista della spec §14.2 e i codici 200/409/422;
  - rotte `GET`/`PUT /platform/sip-tls` e `POST /platform/sip-tls/reload` con `authenticate_platform_admin` e `require_client_addr`;
  - avviso del ripristino di un tenant cifrato con il TLS spento (spec §7.6), nel risultato del ripristino;
  - controllo 16 «SIP cifrato» con `CheckInput` che porta configurazione, sorgente, archivio delle CA, `tls_references`, `TlsGenerationStats`, permessi della cartella e delle sorgenti, `allow_plain_http`.

- [x] **Step 1: Scrivere i test falliti** (certificati con `rcgen`, `config_dir` in una `tempfile::TempDir`, intervallo breve): (`pair.rs`) `valid_pair_is_accepted`, `bad_pairs_are_rejected` (chiave di un altro certificato, scaduto, non ancora valido, senza SAN, PEM troncato, oltre 1 MiB) con messaggi senza contenuto dei file, `sip_tls_pair_debug_hides_key`; (`seclog.rs`) `tls_remote_address_is_parsed` (riga del Task 1); (`sip_tls_api.rs`) `enable_without_source_is_422`, `enable_installs_and_regenerates` (file `0600`, cartella `0700`, `pjsip.conf` con `[transport-tls]`, audit `sip_tls.enable`), `renewal_is_picked_up_by_the_watcher` (audit `sip_tls.cert_changed` con attore «sistema»), `bad_pairs_never_replace_the_active_one` (Review Focus 3), `key_never_leaves_tls_dir` (Review Focus 4: risposte, log catturato, audit), `disable_with_references_is_409` (Review Focus 5), `disable_removes_transport`, `manual_reload_is_audited`, `tenant_session_cannot_reach_platform_sip_tls`, `every_platform_route_requires_admin`; (`serve.rs`) `https_listener_reloads_the_panel_certificate`; (`security_check.rs`) `sip_tls_check_ok_errors_and_warnings` (spento e inutilizzato ok; sorgente rotta, scaduto, tenant cifrato con TLS spento, trunk senza CA → errore; scadenza a 10 giorni, nome non coperto, chiave `o+r`, `allow_plain_http` con telefoni cifrati → avviso); (`backup_api.rs`) `restore_of_encrypted_tenant_with_tls_off_warns`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --lib sip_tls`, `… --lib seclog`, poi sotto lucchetto `… --test sip_tls_api`, `… --test security_check`, `… --test backup_api` e `… --test serve`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** le suite dello Step 2, poi sotto lucchetto `… --test public_routes` (nessuna rotta pubblica nuova) e `… --test security_detection`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: certificato del SIP cifrato e controllo 16`.

### Task 7: Lato tenant — servizi, profilo, provisioning e REST (parallelo al Task 6)

**Files:**
- Modify: `crates/yggdrasil-server/src/services/extensions.rs`, `services/trunks.rs`, `services/phones.rs`, `crates/yggdrasil-server/src/provisioning/profile.rs`, `provisioning/http.rs`, `provisioning/rest.rs` (solo `tenant_router`, se i campi lo richiedono), le rotte REST esistenti di interni e trunk (`extensions.rs`, `trunks.rs`)
- Test: `crates/yggdrasil-server/tests/extensions.rs`, `trunks.rs`, `phones_api.rs`, `provisioning_http.rs` (tutte Mongo)

**Interfaces:**
- Consumes: Task 2 (contratti), Task 4 (`effective_line`, `needs_secure_channel`), Task 5 (validazioni, input, `record_refused`, `tls_references`).
- Produces:
  - servizi di interni, trunk e telefoni con i campi nuovi, le validazioni (stato del TLS letto con `load_sip_tls`) e `tls_available` nelle viste dei form;
  - `profile.rs`: ogni `LineAccount` con trasporto, porta e SRTP effettivi; `PhoneDetail` con `lines[].transport`, `lines[].port`, `lines[].srtp` e gli avvisi `cifrato_rifiutato_in_chiaro`, `certificato_non_copre_host` (SAN di `active` contro l'host SIP);
  - `http.rs`: il passo nuovo della spec §11 dopo la costruzione del profilo dei file con MAC (anche il secondo file Poly e i file personalizzati), con `SECURE_CONFIG_REFUSED`, `record_refused(…, SecureConfigOverHttp, …)`, `warn` con tenant e MAC, nessun evento né limitatore; commento d'intestazione del modulo aggiornato con il passo.

- [x] **Step 1: Scrivere i test falliti:** (`extensions.rs`) `encryption_round_trip_and_422_without_tls`, `put_without_encryption_keeps_it` (Review Focus 5), `encryption_refused_for_phone_without_secure_sip`; (`trunks.rs`) `tls_trunk_round_trip_and_rules`, `put_without_transport_keeps_it`, `transport_change_keeps_approval`; (`phones_api.rs`) `tls_transport_needs_platform_tls`, `detail_shows_effective_lines`, `detail_warns_when_cert_does_not_cover_host`, `permissions_unchanged` (`Lettura` 403 sulle scritture); (`provisioning_http.rs`) `secure_config_is_never_served_plain` (Review Focus 1: `<mac>.cfg` Yealink, secondo file Poly, file con template; 403, nessun evento, nessun limitatore, `last_refused` con motivo), `plain_config_still_served_plain` (telefono senza cifratura con `allow_plain_http` → 200), `common_files_still_served_plain`, `files_follow_extension_encryption` (cambiare la cifratura dell'interno cambia il file del telefono), `logs_never_contain_passwords`.
- [x] **Step 2: Eseguire** sotto lucchetto, una alla volta, `… -p yggdrasil-server --test extensions`, `--test trunks`, `--test phones_api`, `--test provisioning_http`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** le suite dello Step 2, poi sotto lucchetto `--test platform_trunks`, `--test hotdesk`, `--test public_routes`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: cifratura per interno e trunk e provisioning cifrato`.

### Task 8: Pannello web (parallelo al Task 9)

**Files:**
- Modify: `crates/yggdrasil-ui/src/security.rs` (sezione «SIP cifrato»), `crates/yggdrasil-ui/src/phones.rs`, `crates/yggdrasil-ui/src/server/manage.rs` (`MANAGE_MESSAGES`), le server function e le pagine di interni (`pages/extensions.rs`), trunk (`pages/trunks.rs`), telefoni (`pages/phones.rs`), la navigazione di piattaforma, `crates/yggdrasil-server/src/ui_platform.rs`, `ui_extensions.rs`, `ui_trunks.rs`, `ui_phones.rs`, `ui_auth.rs` (`UI_PAGES`, `UI_SERVER_FNS`)
- Create: `crates/yggdrasil-ui/src/pages/sip_tls.rs`, `crates/yggdrasil-ui/src/server/sip_tls.rs`, `crates/yggdrasil-server/src/ui_sip_tls.rs`
- Test: nuovo `crates/yggdrasil-server/tests/ui_sip_tls.rs` (Mongo), `ui_extensions_queues.rs`, `ui_trunks_routes.rs`, `ui_phones.rs`, `ui_routes_declared.rs`, `crates/yggdrasil-ui/tests/no_raw_controls.rs`, `crates/yggdrasil-ui/tests/security_text.rs`

**Interfaces:**
- Consumes: Task 6 e Task 7 (servizi e tipi).
- Produces: in `yggdrasil_ui::security` almeno `SIP_TLS_TITLE = "SIP cifrato"`, `ENCRYPTION_LABEL = "Cifratura"`, `ENCRYPTION_CHOICES: [(&str, &str, &str); 3]` (valore, etichetta, spiegazione), `TLS_OFF_NOTE`, `NO_SOURCE_HELP` (istruzioni di `[sip_tls]`), `RELOAD_NOW = "Ricarica ora"`, `CONFIRM_DISABLE`, `CONFIRM_RESTART`, `fn expiry_label(days: i64) -> String`, i messaggi dei 409/422 della spec; in `yggdrasil_ui::phones` `TRANSPORT_TLS = "TLS"`, le etichette degli avvisi nuovi e di SRTP per linea. Tutti i messaggi che arrivano al browser in `MANAGE_MESSAGES`.

- [x] **Step 1: Scrivere e committare per primi** i testi di `yggdrasil-ui` e i tipi delle server function (commit `feat: testi condivisi del SIP cifrato`): il Task 9 parte da qui.
- [x] **Step 2: Scrivere i test falliti:** (`ui_sip_tls.rs`) pagina `/platform/admin/sip-tls` 200 per l'amministratore e rifiutata per un utente del tenant; stato con fonte, SAN e scadenza; senza fonte l'aiuto e lo Switch disabilitato; spegnimento con il 409 mostrato; «Ricarica ora» con l'errore della coppia; HTML senza la chiave; (`ui_extensions_queues.rs`) RadioGroup «Cifratura» con la nota a TLS spento e il 422 mostrato; colonna «Cifratura»; (`ui_trunks_routes.rs`) trasporto e cifratura del trunk; (`ui_phones.rs`) «TLS» fra i trasporti, linee effettive e avvisi nel dettaglio; (`security_text.rs`) ogni testo nuovo in `MANAGE_MESSAGES`.
- [x] **Step 3: Eseguire** sotto lucchetto `… --test ui_sip_tls`, `--test ui_extensions_queues`, `--test ui_trunks_routes`, `--test ui_phones`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test ui_routes_declared`, `… -p yggdrasil-ui --test no_raw_controls` e `… -p yggdrasil-ui --test security_text`. Atteso: FAIL.
- [x] **Step 4: Implementare** con Card, Badge, Switch, Button, RadioGroup, Select, Data Grid, Alert, AlertDialog e toast Sonner (spec §16), a tutta larghezza.
- [x] **Step 5: Eseguire i test.** Atteso: PASS. Screenshot chiaro e scuro a 1440 e a 390 della pagina «SIP cifrato» (attivo, senza fonte, con errore), del form dell'interno e del dettaglio di un telefono TLS; guardati, correggere quello che si taglia o esce dalla scheda.
- [x] **Step 6: Commit** `feat: SIP cifrato nel pannello`.

### Task 9: TUI (parallelo al Task 8, dopo il suo Step 1)

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/sip_tls.rs`, `crates/yggdrasil-tui/tests/render_sip_tls.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `crates/yggdrasil-tui/src/ui/{extensions,trunks,phones,mod}.rs`, `crates/yggdrasil-server/src/tui_channel/security.rs` (operazioni di piattaforma), `crates/yggdrasil-server/src/tui_channel/dispatch.rs`
- Test: `crates/yggdrasil-tui/tests/render_sip_tls.rs`, `render_phones.rs`, `crates/yggdrasil-server/tests/tui_channel.rs` (Mongo)

**Interfaces:**
- Consumes: Task 6 e 7 (servizi), Task 8 Step 1 (testi).
- Produces: `Op::SipTlsGet`, `Op::SipTlsSet { enabled, restart }`, `Op::SipTlsReload` con nomi `sip_tls_get`, `sip_tls_set`, `sip_tls_reload` in `Op::name`, solo con la sessione di piattaforma; campi `encryption` (interni), `transport`/`encryption` (trunk) e `tls` (telefoni) nelle operazioni esistenti, assenti = tenuti.

- [x] **Step 1: Scrivere i test falliti:** render della vista «SIP cifrato» (attivo, spento, senza fonte, con errore), conferma dello spegnimento con i riferimenti, campo «Cifratura» nel form dell'interno, trasporto `tls` e linee effettive nel dettaglio del telefono; in `tui_channel.rs` le tre operazioni con gli stessi codici e messaggi della REST, rifiutate per una sessione del tenant, e `sip_tls_get` con il JSON che usa la prova.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-tui --test render_sip_tls`, poi sotto lucchetto `… -p yggdrasil-server --test tui_channel`. Atteso: FAIL.
- [x] **Step 3: Implementare** con i testi di `yggdrasil-ui`.
- [x] **Step 4: Eseguire i test,** più `… -p yggdrasil-tui --test render_phones` e `--test render_security`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: SIP cifrato nella TUI`.

### Task 10: Prova end-to-end 16r e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16r` dopo la pulizia della 16q, prima della «16p (seguito)»), `packaging/test/sipp/run.sh` (comandi TLS e SRTP scelti dal Task 1, per esempio `tls-client`), `packaging/test/sipp/Dockerfile` (solo se il Task 1 chiede un pacchetto a versione fissata), `packaging/install-test.sh` (solo se servono porte o file in più), `README.md`, `packaging/README.md`, `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`
- Create: scenari SIPp o script python3 del Task 1 in `packaging/test/sipp/` (per esempio `register-tls.xml`, `call-srtp.xml`, `tlsphone.py`)

**Interfaces:**
- Consumes: tutto.
- Produces: la sezione 16r con i 20 casi della spec §21, riuso della configurazione `direct_tls`, della CA e di `prov-ca`/`prov-get` della 16o; interni 185-187 e tre telefoni propri (numeri e MAC verificati liberi rispetto a 16o-16q), ripuliti a fine sezione insieme a trunk TLS, `allow_plain_http` e TLS di piattaforma.

- [x] **Step 1: Scrivere la sezione 16r**: preparazione (interni, telefoni, SHA-256 dei file, certificati di rinnovo, scaduto, con chiave sbagliata, a 10 giorni e del provider con openssl e la CA della 16o) e i 20 casi; il caso 3 gira prima dell'accensione; il caso 11 verifica la chiamata UDP in corso secondo la scelta del Task 1.
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0, 16o-16r verdi.
- [x] **Step 4: Lo stesso su `alpine-3.22`.** Atteso: exit 0, 16o-16r verdi. Verificato il 2026-12-08 dal giro completo su alpine-3.22 del pezzo 6 (3749 verifiche, 16a-16t verdi).
- [x] **Step 5: Eseguire i test per crate e per suite, uno alla volta** (mai l'intera workspace), più clippy e fmt. Atteso: 0 falliti, nessun container rimasto, nessun `.snap` esistente modificato.
- [x] **Step 6: Aggiornare README, `packaging/README.md`, roadmap, JOURNAL e STATE** con esiti, numero di verifiche per sistema, limiti reali (nessun telefono fisico; SRTP provato come deciso dal Task 1; parti **[ASSUNZIONE]** del Task 1 da confermare su hardware) e i Ruling di questo piano.
- [x] **Step 7: Commit** `test: prova end-to-end del SIP su TLS e SRTP`.

---

## Ruling del piano

1. Ruling: il Task 2 crea tutti i contratti (tipi, campi con `serde(default)`, `Transport::Tls` nei `match` dei generatori con il solo valore del trasporto, `SipTlsShared`, `[sip_tls]`, lettura e scrittura di `platform_config/sip_tls`) — così i Task 3-5 e poi 6-7 lavorano in parallelo senza toccare gli stessi file — costo: fra il Task 2 e il Task 4 un telefono `tls` riceve il trasporto ma non la porta né l'SRTP; il branch non va in `develop` prima della fine.
2. Ruling: `load_sip_tls`/`save_sip_tls` implementate davvero nel Task 2 (non stub) — il Task 3 ne ha bisogno per generare e sono poche righe — costo: i loro test di archivio arrivano solo nel Task 5.
3. Ruling: suite nuove per i blocchi nuovi (`config_gen_tls`, `provisioning_tls`, `sip_tls_store`, `sip_tls_api`, `ui_sip_tls`, `render_sip_tls`) invece di allargare quelle esistenti — i task paralleli non toccano lo stesso file e le asserzioni esistenti restano la prova della compatibilità — costo: sei file di test in più.
4. Ruling: i sei generatori in un solo task (Task 4) — ogni produttore aggiunge poche righe e una riga della tabella del Task 1 — costo: il Task 4 tocca sei file; se diventa lungo si divide per produttore senza cambiare le interfacce.
5. Ruling: gestore del certificato (Task 6) e lato tenant (Task 7) separati per file: `sip_tls/`, `serve.rs`, `security/` contro `services/{extensions,trunks,phones}.rs` e `provisioning/` — il merge resta meccanico — costo: `main.rs` è toccato da entrambi solo nelle righe preparate dal Task 2.
6. Ruling: intervallo del controllo, radice dell'archivio delle CA e `config_dir` sostituibili nei test — un test non può aspettare 10 minuti né scrivere in `/etc` — costo: tre campi in più nello stato condiviso.
7. Ruling: la 16r gira dentro la `direct_tls` della 16o con interni e telefoni propri — riusa CA e certificato e lascia intatti i telefoni di 16o-16q — costo: la 16r dipende dalla preparazione della 16o.
8. Ruling: nessuna ondata finale di revisione pianificata in anticipo — si aggiunge come Task 11 solo se la revisione finale trova problemi, come nel pezzo 3 — costo nullo.
