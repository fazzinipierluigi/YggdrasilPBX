# Telefoni e provisioning HTTPS (Fase 3, pezzo 1) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** inventario dei telefoni per tenant e server di provisioning `/_prov/<token>/<file>` nel binario `yggdrasil`, con file Yealink e Snom generati da funzioni pure, solo HTTPS, token per tenant con rotazione, servizio `provisioning` nel firewall, regola `prov_scan`, limite di frequenza, telefoni sconosciuti, gestione da REST, web, TUI e audit, controllo 14 di `check-security` e prova end-to-end 16o.

**Architecture:**
- **Dominio** in `crates/yggdrasil-telephony/src/provisioning/`: `mac.rs` (MAC normalizzato), `catalog.rs` (modelli e nomi dei file), `model.rs` (telefono, impostazioni del tenant e di piattaforma, `PhoneProfile`), `store.rs` (MongoDB), `yealink.rs` e `snom.rs` (generatori puri), `mod.rs` (ri-esportazioni e `generate`).
- **Server** in `crates/yggdrasil-server/src/provisioning/`: `mod.rs` (`ProvisioningShared` in `AppState`), `index.rs` (indice dei token in memoria), `guard.rs` (limitatore di frequenza e contatore dei MAC sconosciuti per IP), `http.rs` (rotta pubblica), `rest.rs` (REST del tenant e di piattaforma). Servizio unico per REST, web e TUI in `services/phones.rs`.
- **Rete:** `/_prov/` è un servizio a sé (`Service::Provisioning`) nel firewall HTTP del pezzo 7. In `direct_tls` il listener HTTPS marca le richieste come `ClientScheme::Https` e il listener HTTP serve `/_prov/` (per rispondere 403 o, se permesso, servire in chiaro) invece di reindirizzare.
- **UI e TUI** sul modello della sicurezza e dei backup: testi condivisi in `crates/yggdrasil-ui/src/phones.rs`.

**Tech Stack:** Rust (Axum 0.8 e matchit, Leptos/rust-ui, ratatui), MongoDB (driver 3.x), `sha2`, `rand`, `base64` (già presenti), `insta` e `quick-xml` (solo dev), Asterisk 22, SIPp e python3 nei container della prova.

**Spec:** `docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md` (autorità). Se l'esecutore la sposta in `docs/superpowers/specs/2026-12-04-phase3-provisioning-design.md`, aggiorna questo riferimento nello stesso commit.

## Global Constraints

- **Git**
  - Branch `feat/phase3-provisioning` da `develop`.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`, niente riferimenti a Claude.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti. Identificatori Rust in inglese; valori serde e campi JSON come nella spec (`yealink`, `snom`, `udp`, `tcp`, `provisioning`, `prov_scan`, `it`, `en`).
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `timeout -s KILL 900 cargo fmt --all --check` e `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo clippy --workspace --all-targets -- -D warnings` puliti, in due chiamate separate.
- **Test**
  - Sempre `timeout -s KILL 900` davanti a cargo.
  - Mai `cargo test` sull'intera workspace o su tutti i test del server: un crate, un file di test o `--lib` alla volta.
  - Mai `cargo test` in background, mai due suite insieme, mai due comandi cargo nello stesso comando.
  - Ogni comando cargo con `TMPDIR=$PWD/target/tmp`. Ogni suite con MongoDB (testcontainers) sotto lucchetto e con 4 thread, una alla volta, per esempio:
    `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test provisioning_http`
  - Zero container testcontainers rimasti a fine task (`docker ps --filter label=org.testcontainers=true -q` vuoto). Negli agenti in parallelo nessun test con testcontainers nello stesso momento: chi arriva dopo aspetta il lucchetto, e i task paralleli girano le suite Mongo solo dopo il merge dell'altro.
  - Non toccare container, processi o cartelle `duskterm-*`. Mai `pkill -f`: fermare per PID.
  - Worktree con il proprio `target/`: mai `CARGO_TARGET_DIR` condiviso fra checkout. Fra un task e l'altro `cargo clean` se `target/` supera ~300 GB, mai durante una compilazione.
- **Privilegi:** il servizio resta senza privilegi; `packaging/yggdrasil.service`, lo script OpenRC e `install.sh` non cambiano.
- **Segreti:** token di provisioning (attuale e precedente) e password SIP mai in log, audit, eventi di sicurezza, messaggi d'errore, risposte REST (salvo l'URL con il token per chi ha `Phones: Scrittura`) né nell'HTML delle pagine. Nei log il percorso è sempre `/_prov/***/<file>`.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi (guardia `crates/yggdrasil-ui/tests/no_raw_controls.rs`). Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Valori**

  | Voce | Valore |
  |---|---|
  | rotta pubblica | `GET` e `HEAD` su `/_prov/{token}/{file}`; ogni altro metodo 405 |
  | token | 24 byte casuali in base64 URL senza padding (32 caratteri), regex `^[A-Za-z0-9_-]{32}$`, confronto su SHA-256 |
  | nome del file | regex `^[A-Za-z0-9._-]{1,64}$`, niente `..` |
  | MAC | 12 cifre esadecimali minuscole in `_id`; in ingresso `:`, `-`, `.` e maiuscole; mostrato `80:5e:c0:aa:16:01` |
  | collezioni del tenant | `phones`, `provisioning` (`_id: "settings"`), `provisioning_unknown` |
  | documento di piattaforma | `platform_config` `_id: "provisioning"`: `public_url`, `sip_host`, `allow_plain_http` (`false`) |
  | impostazioni del tenant | `token`, `previous_token`, `previous_until` (rotazione + 7 giorni), `sip_host`, `resync_min` 60 (15-1440), `language` `it` (`it`\|`en`), `networks` (CIDR, al massimo 20) |
  | telefono | `vendor` `yealink`\|`snom`, `model` dal catalogo, `extension` facoltativo, `transport` `udp` (predefinito) \| `tcp`, `label` al massimo 100 caratteri senza controllo, `last_fetch {at, ip, file, user_agent (200 caratteri), scheme}` |
  | scrittura di `last_fetch` | al massimo una volta al minuto per telefono, salvo IP o file cambiati |
  | sconosciuti | TTL su `last_seen` di 604 800 s, al massimo 200 per tenant (si cancella il più vecchio) |
  | porta SIP | 5060 fissa |
  | catalogo | Yealink T31P, T31G, T33G, T43U, T44U, T46U, T48U, T53, T53W, T54W, T57W; Snom D713, D717, D735, D785, D862, D865 |
  | `prov_scan` | attiva, soglia 10, finestra 10 minuti, ambito del blocco `web`; MAC sconosciuti contati solo oltre 50 distinti per IP nella finestra |
  | limite di frequenza | 60 richieste al minuto per IP su `/_prov/`, 429 con `Retry-After`, IP fidati esenti, tetto 10 000 IP (si toglie il meno recente) |
  | intestazioni | `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, nessun `Set-Cookie` |
  | risposte negative | 404 con corpo vuoto; schema HTTP rifiutato: 403 «Provisioning solo in HTTPS» |
  | ACL | modulo `Phones`; `tenant-admin` `Scrittura` (seed versione 7), `privacy-admin` `Nessuno` |
  | audit del tenant | `phone.create`, `phone.update`, `phone.delete` (soggetto: MAC), `provisioning.settings`, `provisioning.token.rotate` (soggetto `grazia 7 giorni` o `immediata`), `provisioning.unknown.delete` |
  | audit di piattaforma | `provisioning.settings.set` (soggetto: nomi dei campi cambiati) |
  | errore interno pieno | `L'interno 101 ha già 1 telefono su 1: aumenta “Telefoni registrabili” nella pagina dell'interno` |
  | spento | «Il provisioning non è ancora configurato dalla piattaforma» |
  | `check-security` | controllo 14 «Provisioning» (§15 della spec) |
  | prova | sezione `16o` di `packaging/test/in-container-test.sh`, dopo la 16n, su debian-12 e alpine-3.22 |

## Ordine e parallelismo (nota per l'esecutore)

- Il **Task 1** è il cancello: le sue risposte fissano le chiavi dei generatori (Task 4), i codici dei file comuni Yealink e i nomi Snom (Task 2).
- Il **Task 2** (tipi puri) viene subito dopo, da solo.
- Dopo il Task 2, in parallelo in worktree separati:
  - **Task 3** (archivio MongoDB, migrazione, riferimenti) — usa testcontainers;
  - **Task 4** (generatori) — senza Mongo;
  - **Task 5** (sicurezza e ACL) — test Mongo solo per la migrazione del seed: li gira dopo il merge del Task 3;
  - **Task 6** (listener e schema) — senza Mongo.
  Nessun file in comune fra i quattro, salvo `crates/yggdrasil-telephony/src/lib.rs` (già toccato dal Task 2: gli altri non lo modificano).
- Il **Task 7** (rotta pubblica) dopo i Task 3, 4, 5 e 6.
- Il **Task 8** (servizio, REST, audit, controllo 14) dopo il 7.
- Il **Task 9** (web) e il **Task 10** (TUI) dopo l'8, in parallelo. `crates/yggdrasil-ui/src/phones.rs` e i tipi condivisi li scrive il Task 9 come primo passo e li committa prima che il Task 10 parta. Le suite Mongo dei due girano una alla volta.
- Il **Task 11** alla fine.

## Review Focus

1. **MAC scritto come lo chiede il telefono:** Yealink e Snom possono chiedere `805EC0AA1601.cfg` in maiuscolo, e l'utente lo inserisce con `-` o `.`. Atteso: tutte le forme indicano lo stesso telefono, e un MAC con 11 o 13 cifre o lettere non esadecimali è un nome non riconosciuto (404). Test nel Task 2 (`file_names_accept_uppercase_mac`) e nel Task 7 (`uppercase_mac_file_is_served`).
2. **Token precedente scaduto:** una richiesta con il vecchio token dopo `previous_until`. Atteso: vale come token sconosciuto (404 ed evento `prov_scan`), anche se l'indice non è ancora stato ricostruito. Test nel Task 7 (`previous_token_after_grace_is_unknown`).
3. **Telefono il cui interno non esiste più** (ripristino di un backup, cancellazione fatta a mano nel DB). Atteso: file senza account, 200, nessun 500 e nessun dato di altri interni. Test nel Task 7 (`phone_with_missing_extension_gets_file_without_account`).
4. **IPv6 e IPv4 mappati in IPv6** (`::ffff:10.0.0.5`) nel limitatore, nelle reti del tenant e nel contatore dei MAC. Atteso: lo stesso IP conta una volta sola, con `canonical_ip`. Test nel Task 7 (`mapped_ipv4_shares_the_rate_bucket`).
5. **Due rotazioni di fila** (due amministratori o un doppio clic). Atteso: vale solo il token nuovo e quello immediatamente precedente; il primo smette di funzionare. Test nel Task 3 (`second_rotation_drops_the_first_token`) e nel Task 7 (`index_follows_two_rotations`).

---

### Task 1: Prove preliminari (cancello del piano)

**Files:**
- Create: `docs/progress/tasks/2026-12-04-prova-provisioning.md`
- Create: `crates/yggdrasil-server/tests/provisioning_routing.rs`
- Create: `crates/yggdrasil-telephony/tests/fixtures/provisioning/` (esempi registrati: `yealink-t54w.cfg`, `yealink-common.cfg`, `snom-d785.xml`, `snom-d785.htm`)

Domande, ognuna con l'evidenza (fonte, comando e output) nel documento:
1. **Nomi dei file e chiavi** di Yealink (firmware 86 e successivi) e Snom (firmware 10.x) dalla documentazione ufficiale dei produttori: nome del file con MAC, codici `y0000000000<xx>.cfg` di ogni modello del catalogo, nomi esatti delle chiavi del §8.1 della spec (account, server, trasporto, `auto_provision.*`, `local_time.*`, `lang.*`; `user_realname`, `user_name`, `user_pass`, `user_host`, `setting_server`, `update_policy`, `settings_refresh_timer`, `timezone`, `language`). Decidere se Snom chiede `snom<modello>-<MAC>.htm` (riga 2 della tabella §8.2) e come `snom<modello>.htm` rimanda al file con MAC (`{mac}` nel valore di `setting_server`). Gli esempi registrati vanno nella cartella dei fixture.
2. **Fusi e lingue:** valori di `local_time.time_zone`/`local_time.time_zone_name` (Yealink) e `timezone` (Snom) per `Europe/Rome`, `UTC` e gli altri fusi europei; valori di `lang.gui`/`lang.wui` e di `language` per italiano e inglese.
3. **Comportamento davanti a 404, 403 e 429** (ripetizioni, attesa, rispetto di `Retry-After`) di un Yealink e di uno Snom, dalla documentazione o da un telefono vero se disponibile.
4. **Trasporto:** formato di `user_host` di Snom con TCP (`host;transport=tcp`) e valori di `account.1.sip_server.1.transport_type` di Yealink (0 UDP, 1 TCP).
5. **User-Agent** tipici di Yealink e Snom per dedurre il modello nella scheda «Sconosciuti».
6. **Instradamento:** `/_prov/{token}/{file}` vince su `/{tenant}/…` di `mount_with_tenant_prefix` e sulle pagine Leptos `/{tenant}/admin/{x}`; `HEAD` su una rotta `get` risponde senza corpo; `POST` risponde 405.
7. **Schema in `direct_tls`:** oggi `client_addr_layer` (`crates/yggdrasil-server/src/proxy.rs`) marca anche le richieste del listener HTTPS come `ClientScheme::Http`, e il listener HTTP serve solo `redirect_router()` senza `ClientAddr`. Confermarlo con un test e annotarlo come vincolo per il Task 6.
8. **Container SIPp:** `python3 -c 'import ssl, urllib.request'` funziona nell'immagine `packaging/test/sipp/Dockerfile` (niente `curl`): sarà il client di `prov-get` nel Task 11.

- [x] **Step 1: Scrivere `provisioning_routing.rs`** con un router che unisce `Router::new().route("/_prov/{token}/{file}", get(…))`, `yggdrasil_server::mount_with_tenant_prefix` con una rotta `/{x}/{y}` e una rotta `/{tenant}/admin/{page}`:
  - `prov_route_wins_over_tenant_routes`: `GET /_prov/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/805ec0aa1601.cfg` arriva al gestore del provisioning;
  - `head_is_served_without_body`: `HEAD` → 200 e corpo vuoto;
  - `post_is_405`;
  - `tls_listener_scheme_today_is_http` (domanda 7): con `client_addr_layer` e nessun proxy fidato, `ClientScheme` è `Http`. Il test verrà capovolto dal Task 6.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test provisioning_routing`. Atteso: PASS (se `prov_route_wins_over_tenant_routes` fallisce, il percorso va cambiato prima di proseguire: fermarsi e chiedere).
- [x] **Step 3: Rispondere alle domande 1-5 e 8** nel documento, con i fixture.
- [x] **Step 4: Se una risposta contraddice la spec o questo piano**, scriverlo in fondo al documento sotto «Vincoli per i task successivi», con la correzione proposta.
- [x] **Step 5: Commit** `test: prove preliminari del provisioning`.

### Task 2: Tipi del dominio, MAC, catalogo e nomi dei file

**Files:**
- Create: `crates/yggdrasil-telephony/src/provisioning/mod.rs`, `mac.rs`, `catalog.rs`, `model.rs`
- Modify: `crates/yggdrasil-telephony/src/lib.rs` (`pub mod provisioning;`), `crates/yggdrasil-telephony/src/extension.rs:274` (`generate_sip_password` diventa `pub(crate)`)
- Test: unitari nei moduli

**Interfaces:**
- Consumes: Task 1 (codici dei file comuni Yealink, nomi Snom, User-Agent).
- Produces (in `yggdrasil_telephony::provisioning`):
  - `struct Mac(String)`: `Mac::parse(&str) -> Result<Mac, TelephonyError>` (`InvalidValue("MAC non valido: …")`), `as_str() -> &str` (12 cifre minuscole), `display() -> String` (`80:5e:c0:aa:16:01`); `Serialize`/`Deserialize` come stringa.
  - `enum Vendor { Yealink, Snom }` e `enum Transport { Udp, Tcp }` (`#[serde(rename_all = "lowercase")]`, `Transport: Default = Udp`); `enum FetchScheme { Http, Https }` (`"http"`/`"https"`).
  - `struct ModelInfo { vendor: Vendor, model: &'static str, family: &'static str, common_file: &'static str }` (`y00000000000<xx>.cfg` o `snom<modello>.htm`); `pub const MODELS: &[ModelInfo]` (17 voci della tabella dei Valori); `fn find_model(vendor: Vendor, model: &str) -> Option<&'static ModelInfo>`; `fn model_from_user_agent(user_agent: &str) -> Option<&'static ModelInfo>`.
  - `enum RequestedFile { MacFile { vendor: Vendor, mac: Mac }, Common { model: &'static ModelInfo } }`; `fn parse_file_name(name: &str) -> Option<RequestedFile>` (`<mac>.cfg` → Yealink, `<mac>.xml` → Snom, più `snom<modello>-<MAC>.htm` se il Task 1 lo conferma; i nomi comuni dal catalogo).
  - `fn is_valid_token(&str) -> bool` e `fn is_valid_file_name(&str) -> bool` con le regex dei Valori.
  - `fn generate_token() -> String` (24 byte, come `generate_sip_password`).
  - `fn clean_user_agent(&str) -> String` (caratteri di controllo tolti, al massimo 200 caratteri).
  - `struct Phone { #[serde(rename = "_id")] mac: Mac, vendor, model: String, extension: Option<String>, #[serde(default)] transport, label: Option<String>, created_at: DateTime, #[serde(default)] last_fetch: Option<LastFetch>, #[serde(default)] last_refused: Option<RefusedFetch> }`; `struct LastFetch { at: DateTime, ip: String, file: String, user_agent: String, scheme: FetchScheme }`; `struct RefusedFetch { at: DateTime, ip: String }` (fuori dalle reti del tenant, §9.3).
  - `struct PhoneInput { mac: String, vendor: Vendor, model: String, extension: Option<String>, transport: Transport, label: Option<String> }` con `fn validate(&self) -> Result<Mac, TelephonyError>` (modello del catalogo per quel produttore, etichetta al massimo 100 caratteri senza caratteri di controllo, etichetta vuota → `None`).
  - `struct ProvisioningSettings { token: String, previous_token: Option<String>, previous_until: Option<DateTime>, sip_host: Option<String>, resync_min: u32, language: ProvLanguage, networks: Vec<String> }`; `enum ProvLanguage { It, En }` (predefinito `It`); `struct SettingsInput { sip_host: Option<String>, resync_min: u32, language: ProvLanguage, networks: Vec<String> }` con `validate()` (15-1440; al massimo 20 CIDR validi con `security::Cidr`; `sip_host` come sotto).
  - `struct PlatformProvisioning { public_url: Option<String>, sip_host: Option<String>, allow_plain_http: bool }` (`Default`) con `validate()`: `public_url` `https://host[:porta]` senza percorso né query (`http://` solo con `allow_plain_http`); `sip_host` nome DNS (etichette `[A-Za-z0-9-]`, al massimo 253 caratteri) o IP, senza porta.
  - `fn effective(platform: &PlatformProvisioning, tenant: &ProvisioningSettings) -> Option<Effective { public_url: String, sip_host: String }>`: `None` = provisioning spento (manca `public_url`, oppure mancano sia il `sip_host` di piattaforma sia quello del tenant).
  - `fn provisioning_url(public_url: &str, token: &str) -> String` → `<public_url>/_prov/<token>/`.
  - `struct Account { number: String, display_name: String, sip_username: String, sip_password: String }`; `struct PhoneProfile { mac: Mac, model: &'static ModelInfo, account: Option<Account>, sip_host: String, sip_port: u16, transport: Transport, provisioning_url: String, timezone: String, language: ProvLanguage, resync_min: u32 }`; `struct GeneratedFile { body: Vec<u8>, content_type: &'static str }`.
  - `fn full_message(number: &str, count: usize, max: u8) -> String` (testo dei Valori, «1 telefono» / «2 telefoni»).

- [x] **Step 1: Scrivere i test falliti:**
  - `mac_accepts_separators_and_uppercase` (`80:5E:C0:AA:16:01`, `80-5e-c0-aa-16-01`, `805e.c0aa.1601` → `805ec0aa1601`), `mac_rejects_wrong_length_and_non_hex`, `mac_display_uses_colons`;
  - `file_names_accept_uppercase_mac` (`805EC0AA1601.cfg` → `MacFile { Yealink, 805ec0aa1601 }`), `snom_xml_is_snom`, `common_names_come_from_the_catalog` (`snomD785.htm` → D785; un codice Yealink del Task 1), `unknown_and_hostile_names_are_none` (`../x.cfg`, `805ec0aa160.cfg`, `index.html`, `805ec0aa1601.cfg.bak`);
  - `token_and_file_regexes` (31 e 33 caratteri, `+`, `/`, `..`, 65 caratteri);
  - `generated_token_is_32_url_safe_chars`;
  - `catalog_has_the_17_models_of_the_spec`; `user_agent_suggests_model` (stringhe del Task 1);
  - `phone_input_validation` (modello di un altro produttore, etichetta di 101 caratteri, etichetta con `\n`);
  - `settings_input_limits` (14 e 1441 rifiutati; 21 reti; CIDR non valido);
  - `platform_validation` (`https://pbx.example.it:8443` sì; `https://x/percorso`, `ftp://x`, `http://x` senza `allow_plain_http` no; `sip_host` con `:5060` no);
  - `effective_is_none_until_platform_is_configured` (anche: `sip_host` solo del tenant basta con `public_url`);
  - `clean_user_agent_strips_controls_and_truncates`;
  - `full_message_text` (`full_message("101", 1, 1)` uguale al testo dei Valori).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --lib provisioning`. Atteso: FAIL (moduli assenti).
- [x] **Step 3: Implementare** i tipi e le funzioni dell'Interfaces block. Regex scritte a mano (niente crate `regex` nuovo se non c'è già nel crate).
- [x] **Step 4: Eseguire i test.** Atteso: PASS.
- [x] **Step 5: Commit** `feat: tipi del provisioning, MAC, catalogo e nomi dei file`.

### Task 3: Archivio MongoDB, migrazione, riferimenti e catalogo del backup

**Files:**
- Create: `crates/yggdrasil-telephony/src/provisioning/store.rs`
- Modify: `crates/yggdrasil-telephony/src/provisioning/mod.rs`, `crates/yggdrasil-telephony/src/references.rs:33-72` (`Ref::Phone`), `crates/yggdrasil-telephony/src/extension.rs` (`delete_extension` e `set_extension_options`), `crates/yggdrasil-telephony/src/migrations.rs` (versione 13), `crates/yggdrasil-server/src/backup/catalog.rs:37-74`
- Test: `crates/yggdrasil-telephony/tests/provisioning_store.rs` (Mongo), `crates/yggdrasil-server/tests/backup_mongo.rs`, `crates/yggdrasil-server/tests/backup_cli.rs`

**Interfaces:**
- Consumes: Task 2 (tipi).
- Produces (in `yggdrasil_telephony::provisioning::store`, ri-esportato da `provisioning`):
  - costanti `PHONES_COLLECTION = "phones"`, `PROVISIONING_COLLECTION = "provisioning"`, `SETTINGS_ID = "settings"`, `UNKNOWN_COLLECTION = "provisioning_unknown"`, `PLATFORM_DOC_ID = "provisioning"`, `MAX_UNKNOWN: u64 = 200`, `UNKNOWN_TTL_S: i32 = 604_800`, `GRACE_DAYS: i64 = 7`, `FETCH_WRITE_EVERY_S: i64 = 60`.
  - `async fn create_phone(db: &Database, input: &PhoneInput) -> Result<Phone, TelephonyError>`: valida; interno inesistente → `NotFound`; telefoni dell'interno ≥ `max_devices` → `Conflict(full_message(..))`; MAC già presente → `Conflict("Il telefono 80:5e:c0:aa:16:01 è già nell'inventario")`; toglie la voce dello stesso MAC da `provisioning_unknown`.
  - `async fn update_phone(db, mac: &Mac, input: &PhoneInput) -> Result<Phone, TelephonyError>` (il MAC dell'input deve coincidere: altrimenti `InvalidValue("il MAC non si cambia")`; stesso limite per interno escluso il telefono stesso; `NotFound`).
  - `async fn delete_phone(db, mac: &Mac) -> Result<bool, TelephonyError>`, `find_phone(db, mac) -> Result<Option<Phone>, _>`, `list_phones(db) -> Result<Vec<Phone>, _>` (per MAC), `phones_of_extension(db, number: &str) -> Result<Vec<Phone>, _>`.
  - `async fn record_fetch(db, mac: &Mac, fetch: &LastFetch) -> Result<FetchWrite, TelephonyError>` con `enum FetchWrite { Written { previous_ip: Option<String> }, Skipped }`: aggiornamento condizionato in un solo `update_one` (filtro: `last_fetch` assente, oppure `last_fetch.at` più vecchio di 60 s, oppure IP o file diversi).
  - `async fn record_refused(db, mac: &Mac, ip: &str, at: DateTime) -> Result<(), _>`.
  - `async fn load_settings(db) -> Result<ProvisioningSettings, TelephonyError>`: se manca, crea il documento con un token nuovo (`update_one` con `$setOnInsert` e `upsert`, poi rilettura: due letture simultanee vedono lo stesso token).
  - `async fn peek_settings(db) -> Result<Option<ProvisioningSettings>, _>` (senza creare: serve all'indice).
  - `async fn save_settings(db, input: &SettingsInput) -> Result<ProvisioningSettings, _>` (token invariato).
  - `async fn rotate_token(db, immediate: bool, now: DateTime) -> Result<ProvisioningSettings, _>`: `previous_token` = token attuale e `previous_until` = `now` + 7 giorni; con `immediate` entrambi `None`.
  - `async fn note_unknown(db, mac: &Mac, ip: &str, file: &str, user_agent: &str, now: DateTime) -> Result<(), _>` (upsert con `$setOnInsert first_seen`, `$set last_seen/ip/file/user_agent`, `$inc count`; poi, se i documenti superano 200, cancella quelli con `last_seen` più vecchio); `list_unknown(db) -> Result<Vec<UnknownPhone>, _>` (dal più recente); `delete_unknown(db, mac) -> Result<bool, _>`; `struct UnknownPhone { #[serde(rename = "_id")] mac: Mac, first_seen, last_seen, ip, file, user_agent, count: u32 }`.
  - `async fn load_platform(control: &Database) -> Result<PlatformProvisioning, _>` (predefinito se manca) e `save_platform(control, &PlatformProvisioning) -> Result<(), _>` (valida).
  - `Ref::Phone(String)` con testo `phone 80:5e:c0:aa:16:01`.
  - Migrazione `TELEPHONY_MIGRATIONS` versione 13 «telefoni e provisioning: indice dell'interno dei telefoni, TTL dei telefoni sconosciuti (down: cancella phones, provisioning_unknown e il documento settings di provisioning)»: crea l'indice `{extension: 1}` di `phones` e l'indice TTL `{last_seen: 1}` con `expireAfterSeconds: 604800` di `provisioning_unknown`.

- [x] **Step 1: Scrivere i test falliti** (Mongo, `provisioning_store.rs`):
  - `create_list_update_delete_phone`; `duplicate_mac_is_conflict`; `phone_for_missing_extension_is_not_found`;
  - `extension_full_is_conflict_with_the_message` (interno 101 con `max_devices = 1` e un telefono: il secondo riceve esattamente il testo dei Valori);
  - `lowering_max_devices_below_phones_is_refused` (`set_extension_options` con 1 e due telefoni → `Conflict` con `full_message("101", 2, 1)`);
  - `extension_with_phones_cannot_be_deleted` (`InUse(["phone 80:5e:c0:aa:16:01"])`);
  - `update_cannot_change_mac`;
  - `record_fetch_writes_at_most_once_a_minute_unless_ip_or_file_change` (tre scritture nello stesso minuto: `Written`, `Skipped`, `Written { previous_ip }` con IP nuovo);
  - `settings_are_created_once_with_a_token` (due `load_settings` simultanee con `tokio::join!` → stesso token);
  - `rotation_with_grace_keeps_previous_for_7_days`; `immediate_rotation_clears_previous`; `second_rotation_drops_the_first_token`;
  - `unknown_is_capped_at_200_and_has_ttl_index` (201 MAC → 200 documenti, manca il più vecchio; l'indice TTL ha `expireAfterSeconds: 604800`);
  - `creating_a_phone_removes_its_unknown_entry`;
  - `platform_document_round_trip_and_defaults`;
  - `migration_13_up_and_down`.
- [x] **Step 2: Aggiornare i test del backup:** in `backup_mongo.rs` `every_collection_is_classified_exactly_once` deve coprire le collezioni nuove (resta com'è: fallisce finché il catalogo non le classifica); in `backup_cli.rs` aggiungere `full_restore_restores_the_provisioning_platform_document`.
- [x] **Step 3: Eseguire**, uno alla volta:
  - `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_store`
  - `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test backup_mongo`
  Atteso: FAIL.
- [x] **Step 4: Implementare.** Catalogo del backup: `"phones"` e `"provisioning"` in `TENANT_INCLUDED`, `"provisioning_unknown"` in `TENANT_EXCLUDED`. Il documento `platform_config` `provisioning` non richiede codice: il ripristino completo copia `platform_config` tranne le regole di `keep_target_platform_config` (`backup/cli.rs:476`).
- [x] **Step 5: Eseguire** le due suite dello Step 3, poi `… --test backup_cli`, `… -p yggdrasil-telephony --test extension`. Atteso: PASS.
- [x] **Step 6: Commit** `feat: archivio dei telefoni e delle impostazioni del provisioning`.

### Task 4: Generatori Yealink e Snom

**Files:**
- Create: `crates/yggdrasil-telephony/src/provisioning/yealink.rs`, `crates/yggdrasil-telephony/src/provisioning/snom.rs`, `crates/yggdrasil-telephony/tests/provisioning_files.rs`, snapshot in `crates/yggdrasil-telephony/tests/snapshots/`
- Modify: `crates/yggdrasil-telephony/src/provisioning/mod.rs`, `crates/yggdrasil-telephony/Cargo.toml` (`[dev-dependencies]`: `insta` con la versione esatta scritta da `cargo add --dev insta`, `quick-xml = "0.41.0"`, già nel `Cargo.lock`)

**Interfaces:**
- Consumes: Task 2 (`PhoneProfile`, `ModelInfo`, `GeneratedFile`, `ProvLanguage`), Task 1 (chiavi, fusi, lingue, fixture).
- Produces (in `yggdrasil_telephony::provisioning`):
  - `fn generate(profile: &PhoneProfile) -> GeneratedFile` (sceglie per `profile.model.vendor`); `yealink::mac_file(&PhoneProfile) -> GeneratedFile` (`text/plain; charset=utf-8`); `snom::mac_file(&PhoneProfile) -> GeneratedFile` (`application/xml; charset=utf-8`).
  - `fn generate_common(model: &'static ModelInfo, common: &CommonProfile) -> GeneratedFile` con `struct CommonProfile { provisioning_url: String, timezone: String, language: ProvLanguage, resync_min: u32 }`: Yealink, file minimo senza account; Snom `snom<modello>.htm`, rimando al file con `{mac}`.
  - `fn preview(profile: &PhoneProfile) -> String`: genera con `sip_password = "********"` e il token dell'URL sostituito da `<token>` **prima** della generazione (mai un cerca-e-sostituisci sul file vero).
  - `fn yealink_value(text: &str) -> String` (toglie `\r`, `\n` e i caratteri di controllo, al massimo 99 caratteri) e `fn xml_escape(text: &str) -> String` (`&`, `<`, `>`, `"`, `'`).
  - Tabelle dei fusi e delle lingue del Task 1; un fuso non in tabella usa la differenza da UTC calcolata con `jiff` per Yealink e `GMT` per Snom.

- [x] **Step 1: Scrivere i test falliti** (`provisioning_files.rs`, puri):
  - snapshot `insta`: `yealink_t54w_udp`, `yealink_t54w_tcp`, `yealink_without_account`, `yealink_common`, `snom_d785_udp`, `snom_d785_tcp`, `snom_without_account`, `snom_common_d785`;
  - `hostile_display_name_yealink_stays_on_one_line` (nome con `"`, `<`, `&`, `\r\n`, `%`, `\u{202e}` ed emoji: nessuna riga in più, nessuna chiave iniettata come `account.1.password = x` nel nome);
  - `hostile_display_name_snom_is_well_formed_xml` (parsing completo con `quick_xml::Reader`, nessun errore; il nome riletto coincide con quello originale tolti i caratteri di controllo);
  - `files_match_the_task1_examples` (per ogni chiave degli esempi registrati, il valore generato con lo stesso profilo coincide);
  - `transport_values` (Yealink `transport_type = 1` con TCP, `0` con UDP; Snom `user_host` con `;transport=tcp` solo con TCP);
  - `common_files_have_no_secrets` (né `sip_password`, né `sip_username`, né il nome dell'interno);
  - `file_contains_only_its_extension` (profilo dell'interno 190: nessun `191`, nessun altro `sip_username`);
  - `preview_has_no_password_and_no_token` (password e token veri assenti; `********` e `<token>` presenti, con l'escape del formato);
  - `provisioning_url_and_resync_are_in_every_file` (`auto_provision.server.url`, `auto_provision.repeat.minutes = 60`; `setting_server`, `settings_refresh_timer` = 3600).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test provisioning_files`. Atteso: FAIL.
- [x] **Step 3: Implementare** i generatori come scrittura diretta di righe (Yealink: `#!version:1.0.0.1` in testa, `chiave = valore`) e di XML (`<?xml version="1.0" encoding="utf-8"?>`, `<settings><phone-settings>…`), con le chiavi del §8.1 della spec e i nomi del Task 1. Accettare gli snapshot con `cargo insta review` solo dopo averli letti.
- [x] **Step 4: Eseguire i test.** Atteso: PASS.
- [x] **Step 5: Commit** `feat: generatori dei file di provisioning Yealink e Snom`.

### Task 5: Sicurezza e ACL — servizio `provisioning`, regola `prov_scan`, modulo `Phones`

**Files:**
- Modify: `crates/yggdrasil-telephony/src/security.rs:194-330` e `:420-429`; `crates/yggdrasil-server/src/security/firewall.rs:20-40`; `crates/yggdrasil-server/src/security/detector.rs`; `crates/yggdrasil-server/src/security/runner.rs:20-44`; `crates/yggdrasil-server/src/security/rest.rs` (eventi con `detail`); `crates/yggdrasil-server/src/services/security.rs` (`RulesInput`); `crates/yggdrasil-acl/src/module.rs:4-31`; `crates/yggdrasil-acl/src/seed.rs` (versione 7); `crates/yggdrasil-ui/src/security.rs:89-104` (`SERVICES`, `RULES`); `crates/yggdrasil-tui/src/protocol.rs` (`DetectionSettings` con `prov_scan`, `#[serde(default)]`) e i letterali che non compilano più
- Test: `crates/yggdrasil-telephony/tests/security.rs`, unitari in `firewall.rs` e `detector.rs`, `crates/yggdrasil-acl` (test del seed), `crates/yggdrasil-server/tests/security_api.rs`

**Interfaces:**
- Consumes: niente dai task precedenti.
- Produces:
  - `Service::Provisioning` (`"provisioning"`); `ServiceAccess { …, #[serde(default)] pub provisioning: Access }` e `get` per il nuovo servizio.
  - `RuleId::ProvScan` e `BanRule::ProvScan` (`"prov_scan"`); `SecuritySettings { …, pub prov_scan: RuleSettings }` predefinito `RuleSettings::on(10)` (documenti salvati senza il campo: predefinito, grazie a `#[serde(default)]` sulla struct); `validate` e `rule()` lo coprono.
  - `firewall::service_of`: `is_segment(path, "/_prov")` → `Some(Service::Provisioning)`.
  - `detector::Observation::ProvScan { ip: IpAddr, note: ProvScanNote }` con `enum ProvScanNote { InvalidToken, UnknownToken, UnknownMacs { tenant: String } }`; `ban_rule(RuleId::ProvScan) = (BanRule::ProvScan, BanScope::Web)`; `EventRow { …, pub detail: Option<String> }` con `token non valido`, `token sconosciuto`, `tenant <slug>`; `source` `"provisioning"`.
  - `runner::report_prov_scan(state: &AppState, ip: IpAddr, note: ProvScanNote)` (come `report_login_failure`), più `spawn_prov_scan` che non attende.
  - `Module::Phones`; seed versione 7 «modulo Phones: Scrittura a tenant-admin, Nessuno a privacy-admin», con `PHONES_GRANTS` e `PHONES_MODULES` sul modello di `VOICEMAIL_CONF_GRANTS`.
  - Testi: `SERVICES` con `("provisioning", "Provisioning dei telefoni")`; `RULES` con `("prov_scan", "Scansione del provisioning")`. Le righe visibili nelle pagine e nella TUI le aggiungono i Task 9 e 10.

- [x] **Step 1: Scrivere i test falliti:**
  - `service_access_without_provisioning_field_is_tutti` (documento salvato senza `provisioning`);
  - `settings_without_prov_scan_get_the_default` (attiva, 10, 10);
  - `prov_paths_are_provisioning` (`/_prov/x/y`, `/_prov`), e `/_provx/a` resta `WebTenant`;
  - `prov_scan_bans_after_10_events_with_scope_web`; `prov_scan_ignores_trusted_ips`; `prov_scan_event_detail_never_contains_a_token` (le tre note producono solo i tre testi);
  - `web_ban_blocks_provisioning_too` (`FirewallSnapshot::web_admitted(ip, Service::Provisioning)` falso con un blocco `web`);
  - `trusted_only_provisioning_does_not_touch_web_tenant` e viceversa;
  - seed: `seed_v7_grants_phones_to_tenant_admin_only` (Mongo);
  - `security_api.rs`: `settings_round_trip_includes_prov_scan`, `events_have_detail`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --lib security`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-telephony --test security`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** i due comandi dello Step 2, poi (dopo il merge del Task 3, sotto lucchetto) `… -p yggdrasil-acl` e `… -p yggdrasil-server --test security_api`, `… --test security_detection`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: servizio provisioning, regola prov_scan e modulo Phones`.

### Task 6: Listener — schema HTTPS in `direct_tls`, `/_prov/` sul listener HTTP, rotte pubbliche dichiarate

**Files:**
- Modify: `crates/yggdrasil-server/src/proxy.rs:20-70`, `crates/yggdrasil-server/src/serve.rs`, `crates/yggdrasil-server/src/lifecycle.rs:47-80`, `crates/yggdrasil-server/src/main.rs` (chiamate a `run` e `run_with_asterisk`), `crates/yggdrasil-server/src/health.rs`, `crates/yggdrasil-acl/src/permission.rs` (`PublicRoute`), `crates/yggdrasil-server/src/lib.rs`
- Test: `crates/yggdrasil-server/tests/proxy.rs`, `crates/yggdrasil-server/tests/serve.rs`, `crates/yggdrasil-server/tests/provisioning_routing.rs` (capovolge `tls_listener_scheme_today_is_http`), `crates/yggdrasil-server/tests/public_routes.rs`

**Interfaces:**
- Consumes: Task 1 (domanda 7).
- Produces:
  - `pub struct ClientInfoConfig { pub trusted_proxies: Vec<Cidr>, pub tls_listener: bool }`; `client_addr_layer(State<Arc<ClientInfoConfig>>, …)`: con `tls_listener` lo schema è `Https`.
  - `pub async fn run_with_plain(config: Config, app: Router, plain_app: Router, shutdown) -> Result<(), ServerConfigError>`; `run` resta con la firma di oggi e chiama `run_with_plain(…, Router::new(), …)`. In `direct_tls`: il listener HTTPS usa `tls_listener: true`; il listener HTTP serve `plain_app` con `fallback` al reindirizzamento di oggi, sotto `client_addr_layer` con `tls_listener: false` e `into_make_service_with_connect_info::<SocketAddr>()`. In `direct_http` e `behind_proxy` `plain_app` non si usa (l'app principale contiene già `/_prov/`).
  - `run_with_asterisk` riceve un parametro in più `plain_app: Router` (dopo `app`).
  - `yggdrasil_acl::PublicRoute { route: &'static str, reason: &'static str }` raccolto con `inventory`; `health.rs` dichiara `GET /healthz`. Il Task 7 dichiarerà `GET|HEAD /_prov/{token}/{file}`.

- [x] **Step 1: Scrivere i test falliti:**
  - `proxy.rs`: `tls_listener_marks_https_even_without_forwarded_proto`; `plain_listener_ignores_forwarded_proto_from_untrusted_peer` (resta `Http`);
  - `serve.rs`: `direct_tls_plain_listener_serves_plain_app_routes_and_redirects_the_rest` (con i certificati dei fixture: `GET http://…/_prov/a/b` arriva alla rotta di `plain_app` con `ClientScheme::Http` e `ClientAddr`; `GET http://…/acme/login` → 301);
  - `provisioning_routing.rs`: `tls_listener_scheme_is_https`;
  - `public_routes.rs`: `public_routes_are_exactly_the_declared_ones` (l'insieme delle `PublicRoute` è `{"GET /healthz"}`; il Task 7 aggiunge la sua).
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test proxy`, poi `--test serve`, `--test provisioning_routing`, `--test public_routes`. Atteso: FAIL.
- [x] **Step 3: Implementare.** Il reindirizzamento di `redirect.rs` diventa `pub(crate) async fn redirect_to_https` riusabile come `fallback`.
- [x] **Step 4: Eseguire** i quattro comandi, poi `--test redirect`, `--test tls`, `--test lifecycle`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: schema HTTPS del listener TLS e rotte del listener HTTP`.

### Task 7: Rotta pubblica `/_prov/`, indice dei token, limitatore e telefoni sconosciuti

**Files:**
- Create: `crates/yggdrasil-server/src/provisioning/mod.rs`, `index.rs`, `guard.rs`, `http.rs`
- Modify: `crates/yggdrasil-server/src/lib.rs` (`pub mod provisioning;`), `crates/yggdrasil-server/src/tenant.rs:64-107` (`AppState.provisioning`), ogni letterale `AppState { … }` (elenco con `grep -rln "AppState {" crates/yggdrasil-server`: aggiungere `provisioning: Default::default(),`), `crates/yggdrasil-server/src/main.rs` (montaggio in `placeholder_app` prima dello strato `http_firewall`; `plain_app` per `run_with_asterisk` con lo stesso firewall; indice costruito all'avvio dopo le migrazioni; task di aggiornamento con `state.shutdown`), `crates/yggdrasil-server/tests/public_routes.rs`
- Test: `crates/yggdrasil-server/tests/provisioning_http.rs` (Mongo), unitari in `guard.rs` e `index.rs`

**Interfaces:**
- Consumes: Task 2 (`parse_file_name`, `is_valid_token`, `is_valid_file_name`, `effective`, `provisioning_url`, `PhoneProfile`, `clean_user_agent`), Task 3 (`find_phone`, `record_fetch`, `record_refused`, `note_unknown`, `peek_settings`, `load_platform`), Task 4 (`generate`, `generate_common`), Task 5 (`report_prov_scan`, `ProvScanNote`, `Service::Provisioning`, `SecuritySettings.prov_scan`), Task 6 (`run_with_plain`, `ClientScheme::Https`, `PublicRoute`).
- Produces:
  - `#[derive(Clone, Default)] pub struct ProvisioningShared` con `index: Arc<RwLock<TokenIndex>>`, `platform: Arc<RwLock<PlatformProvisioning>>`, `guard: Arc<Mutex<Guard>>`; metodi `platform() -> PlatformProvisioning`, `set_platform(PlatformProvisioning)`.
  - `index.rs`: `struct TokenIndex` (`HashMap<[u8; 32], IndexEntry { slug: String, valid_until: Option<DateTime> }>`); `fn lookup(&self, token: &str, now: DateTime) -> Option<&str>` (hash SHA-256 del token, poi la mappa: nessun confronto carattere per carattere; scaduto → `None`); `async fn rebuild_index(state: &AppState) -> Result<(), ServiceError>` (tutti i tenant registrati, con `peek_settings`: un tenant senza impostazioni non ha token); `async fn refresh_tenant(state: &AppState, slug: &str) -> Result<(), ServiceError>`; `async fn run_index_refresh(state: AppState)` ogni 60 s fino a `state.shutdown` (copre i ripristini e le modifiche fatte da altri processi).
  - `guard.rs`: `struct RateLimiter` con `fn check(&mut self, ip: IpAddr, now: Instant) -> Result<(), Duration>` (secchiello da 60 al minuto; `Err(retry_after)`; tetto 10 000 IP, si toglie quello usato meno di recente); `struct UnknownMacs` con `fn over_threshold(&mut self, ip: IpAddr, mac: &Mac, now: Instant, window: Duration) -> bool` (vero quando i MAC distinti dello stesso IP nella finestra superano 50; tetto 10 000 IP); `struct Guard { pub rate: RateLimiter, pub unknown: UnknownMacs }`. IP sempre passati da `canonical_ip`.
  - `http.rs`: `pub const PROV_ROUTE: &str = "/_prov/{token}/{file}"`; `pub fn router(state: AppState) -> Router` (solo `get`, `HEAD` incluso da axum); `fn masked_path(file: &str) -> String` → `/_prov/***/<file>`; dichiarazione `PublicRoute { route: "GET|HEAD /_prov/{token}/{file}", reason: "provisioning dei telefoni: autenticato dal token del tenant e dal MAC nell'inventario" }`.
  - Ordine delle decisioni del gestore (ognuna è un test; «404» = 404 con corpo vuoto e le intestazioni dei Valori):
    1. IP non fidato e limitatore pieno → 429 con `Retry-After` (secondi interi, almeno 1), nessun evento.
    2. Schema `Http` senza (`allow_plain_http` **e** `Verdict::Trusted`) → 403 «Provisioning solo in HTTPS», nessun evento. Prima di guardare il token: il token arrivato in chiaro non si elabora.
    3. Token di formato non valido → evento `InvalidToken`, 404. Nome del file non valido → 404.
    4. `TokenIndex::lookup` → nessuno → evento `UnknownToken`, 404.
    5. Tenant non `Active` (lettura di `tenants` per `_id`) → 404, nessun evento.
    6. `effective(…)` è `None` → 404, nessun evento.
    7. `networks` del tenant non vuote e IP fuori → 404, nessun evento; se il file è con MAC e il telefono esiste, `record_refused`.
    8. `parse_file_name` → `None` → 404, nessun evento.
    9. File comune → 200 con `generate_common`.
    10. File con MAC: telefono assente → se `UnknownMacs::over_threshold` evento `UnknownMacs { tenant }` e niente scrittura, altrimenti `note_unknown`; 404. Produttore diverso → 404, nessun evento.
    11. Profilo: interno assente o non assegnato → senza account; host SIP del tenant, poi di piattaforma; porta 5060; URL con il token **attuale**; fuso da `TenantSettings.timezone`. 200 con `generate`; poi `record_fetch` e, con `Written { previous_ip: Some(old) }` diverso, `tracing::info!` con MAC, IP vecchio e nuovo.
  - Log: solo `masked_path`; mai il token, mai il corpo.

- [x] **Step 1: Scrivere i test falliti** (`provisioning_http.rs`, Mongo, con l'app di `main.rs` riprodotta come negli altri test e `ClientAddr`/`ClientScheme` inseriti a mano):
  - `provisioning_off_is_404_without_events`;
  - `yealink_file_over_https_is_200_with_headers` (`Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, nessun `Set-Cookie`; contiene `acme-190`, la password e l'URL col token);
  - `head_returns_headers_without_body`; `post_is_405`;
  - `uppercase_mac_file_is_served`;
  - `common_file_needs_only_the_token`;
  - `unknown_token_is_404_and_an_event`; `invalid_token_is_404_and_an_event`; `ten_unknown_tokens_ban_the_ip_with_scope_web`;
  - `previous_token_works_during_grace_and_serves_the_new_url`; `previous_token_after_grace_is_unknown`; `index_follows_two_rotations`;
  - `token_of_a_suspended_tenant_is_404_without_event`;
  - `other_tenant_mac_is_404` (token di acme con un MAC di beta, e viceversa); `snom_name_for_a_yealink_mac_is_404`;
  - `unknown_mac_is_listed_and_not_an_event`; `over_50_unknown_macs_from_one_ip_become_events_and_stop_writing`; `thirty_unknown_macs_do_not_ban`;
  - `plain_http_is_403_without_redirect_and_without_event`; `plain_http_allowed_only_from_trusted`;
  - `tenant_networks_outside_is_404_without_event_and_recorded_on_the_phone`;
  - `rate_limit_returns_429_with_retry_after_and_no_ban`; `trusted_ip_is_not_rate_limited`; `mapped_ipv4_shares_the_rate_bucket`;
  - `phone_with_missing_extension_gets_file_without_account`; `phone_without_extension_gets_file_without_account`;
  - `regenerated_password_is_in_the_next_file`;
  - `hot_desk_phone_gets_the_desk_credentials`;
  - `logs_never_contain_token_or_password` (sottoscrittore `tracing` di prova che raccoglie tutte le righe durante: uno scaricamento riuscito, un token sconosciuto, un 403 per lo schema e un cambio di IP; nessuna riga contiene il token, il token precedente o la password; c'è `/_prov/***/805ec0aa1601.cfg`);
  - `last_fetch_is_written_at_most_once_a_minute`;
  - unitari in `guard.rs`: `bucket_refills_at_60_per_minute`, `limiter_keeps_at_most_10000_ips`, `unknown_macs_threshold_is_more_than_50_distinct`; in `index.rs`: `lookup_is_by_hash_and_respects_valid_until`.
  - `public_routes.rs`: l'insieme diventa `{"GET /healthz", "GET|HEAD /_prov/{token}/{file}"}`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock timeout -s KILL 900 cargo test -p yggdrasil-server --test provisioning_http`. Atteso: FAIL.
- [x] **Step 3: Implementare.** Il limitatore e il contatore stanno sotto un `std::sync::Mutex` tenuto senza `await`. Lo stato del tenant si legge per richiesta (vedi i Ruling). `AppState.provisioning` con `Default`.
- [x] **Step 4: Eseguire** lo Step 2, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --lib provisioning`, `… --test public_routes`, e sotto lucchetto `… --test security_firewall`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: rotta pubblica del provisioning con indice dei token e limiti`.

### Task 8: Servizio, REST, audit e controllo 14

**Files:**
- Create: `crates/yggdrasil-server/src/services/phones.rs`, `crates/yggdrasil-server/src/provisioning/rest.rs`
- Modify: `crates/yggdrasil-server/src/services/mod.rs`, `crates/yggdrasil-server/src/services/audit.rs` (azioni), `crates/yggdrasil-server/src/services/platform_audit.rs` (`PROVISIONING_SETTINGS_SET`), `crates/yggdrasil-server/src/security/check.rs` (`ProvisioningCheckInput`, `check_provisioning`, raccolta in `gather_common`), `crates/yggdrasil-ui/src/security.rs:140` (`CHECK_TEXTS` da 13 a 14 voci), `crates/yggdrasil-server/src/main.rs` (`provisioning::rest::router`)
- Test: `crates/yggdrasil-server/tests/phones_api.rs` (Mongo), `crates/yggdrasil-server/tests/security_check.rs`

**Interfaces:**
- Consumes: Task 3 (archivio), Task 4 (`preview`), Task 7 (`ProvisioningShared`, `refresh_tenant`, `set_platform`).
- Produces (`services::phones`, usato da REST, web e TUI):
  - `struct PhoneRow { mac: String /* 80:5e:… */, vendor: Vendor, model: String, extension: Option<String>, label: Option<String>, last_fetch_at: Option<DateTime>, last_fetch_ip: Option<String>, last_fetch_scheme: Option<FetchScheme> }`.
  - `struct PhoneDetail { phone: PhoneRow, transport: Transport, last_fetch: Option<LastFetch>, last_refused: Option<RefusedFetch>, warnings: Vec<PhoneWarning> }`; `enum PhoneWarning { ProvisioningOff, FetchedOverHttp, OutsideAllowedNetworks, NeverFetched }` (serde `provisioning_spento`, `scaricato_in_http`, `fuori_reti_ammesse`, `mai_scaricato`).
  - `async fn list(state: &AppState, tenant: &TenantContext) -> Result<Vec<PhoneRow>, ServiceError>`; `get(…, mac: &str) -> Result<PhoneDetail, _>`; `create(…, user: &str, input: PhoneInput) -> Result<PhoneDetail, _>`; `update(…, user, mac, input)`; `delete(…, user, mac) -> Result<(), _>`; `preview(…, mac) -> Result<String, _>`; `phones_of_extension(…, number) -> Result<Vec<PhoneRow>, _>` (per la pagina dell'interno).
  - `struct ProvisioningView { url: Option<String>, url_masked: bool, enabled: bool, previous_until: Option<DateTime>, sip_host: Option<String>, resync_min: u32, language: ProvLanguage, networks: Vec<String> }`; `async fn settings(state, tenant, can_write: bool) -> Result<ProvisioningView, _>` (senza `Scrittura` l'URL è `…/_prov/********/` e `url_masked: true`; spento: `url: None`); `save_settings(state, tenant, user, SettingsInput)`; `rotate(state, tenant, user, immediate: bool) -> Result<ProvisioningView, _>`; `unknown(state, tenant) -> Result<Vec<UnknownRow>, _>` con `UnknownRow { mac, vendor_hint: Option<Vendor>, model_hint: Option<String>, ip, user_agent, first_seen, last_seen, count }`; `delete_unknown(state, tenant, user, mac)`.
  - `async fn platform(state) -> Result<PlatformProvisioning, _>`; `async fn save_platform(state, ctx: &PlatformCtx, input: PlatformProvisioning) -> Result<(), _>` (valida, salva, `set_platform`, audit col soggetto uguale ai nomi dei campi cambiati separati da virgola, per esempio `public_url, sip_host`).
  - Dopo ogni rotazione o salvataggio: `refresh_tenant`.
  - Audit del tenant: costanti `PHONE_CREATE`, `PHONE_UPDATE`, `PHONE_DELETE`, `PROVISIONING_SETTINGS`, `PROVISIONING_TOKEN_ROTATE`, `PROVISIONING_UNKNOWN_DELETE` con i valori dei Valori.
  - REST con le rotte e i permessi del §10.1 e §10.2 della spec (JSON; `RequiredPermission` con `route_layer` come `extensions.rs:519-590`; una `PermissionDeclaration` per rotta). Codici: 201 creazione, 204 cancellazione, 409 MAC presente o interno pieno, 422 validazione, 404 MAC che non c'è. `POST /{slug}/provisioning/token` con corpo facoltativo `{"immediate": bool}`. `GET /{slug}/phones/{mac}/preview` risponde `text/plain`.
  - `check.rs`: `struct ProvisioningCheckInput { enabled: bool, allow_plain_http: bool, public_url_http: bool, any_tenant_has_phones: bool, widest_trusted: Vec<Cidr> }` in `CheckInput.provisioning`; `fn check_provisioning(input: &CheckInput) -> CheckResult` (id 14) con le regole del §15: errore se `allow_plain_http` e una rete fidata IPv4 con prefisso < 8 o IPv6 < 32; avvisi per `allow_plain_http`, `direct_http` con telefoni, `public_url` `http://`; `ok` altrimenti. Testo 14 in `CHECK_TEXTS`: titolo «Provisioning», rimedio «Servi il provisioning solo in HTTPS: spegni l'HTTP in chiaro e usa direct_tls o behind_proxy con un certificato valido».

- [x] **Step 1: Scrivere i test falliti** (`phones_api.rs`):
  - `crud_and_codes` (201, 409 duplicato, 409 interno pieno col testo, 422 modello sbagliato, 404, 204 e poi il file 404 dalla rotta pubblica);
  - `mac_is_immutable_on_put`;
  - `detail_has_warnings` (spento; scaricato in HTTP; IP fuori dalle «Reti ammesse» dell'interno; mai scaricato);
  - `preview_masks_password_and_token`;
  - `settings_url_only_with_scrittura` (ruolo `Phones: Lettura` → `url_masked: true`, nessun token nel corpo);
  - `rotation_endpoint_with_and_without_immediate` (corpo assente = grazia);
  - `unknown_list_and_delete`;
  - `permissions` (senza `Phones` 403 su ogni rotta; `Elenco` vede solo l'elenco);
  - `audit_entries_never_contain_tokens_or_passwords` (azioni dei Valori; soggetti `grazia 7 giorni`, `immediata`, MAC);
  - `platform_settings_validation_and_audit` (422 su `https://x/percorso`; audit `provisioning.settings.set` con soggetto `public_url, sip_host`);
  - `every_phone_route_declares_its_permission` (come `call_routes.rs:713`);
  - `security_check.rs`: `provisioning_check_ok_when_off`, `…_warns_on_plain_http`, `…_warns_on_direct_http_with_phones`, `…_warns_on_http_public_url`, `…_errors_on_plain_http_with_wide_trusted_network` (`10.0.0.0/7` errore, `10.0.0.0/8` solo avviso), `fourteen_checks`.
- [x] **Step 2: Eseguire**, uno alla volta e sotto lucchetto, `… --test phones_api` e `… --test security_check`. Atteso: FAIL.
- [x] **Step 3: Implementare.**
- [x] **Step 4: Eseguire** le due suite, poi `… --test extensions` e `… --test security_api`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: REST, audit e controllo del provisioning`.

### Task 9: Pannello web

**Files:**
- Create: `crates/yggdrasil-ui/src/phones.rs` (testi, etichette, validazioni condivisi), `crates/yggdrasil-ui/src/server/phones.rs`, `crates/yggdrasil-ui/src/pages/phones.rs`, `crates/yggdrasil-ui/src/pages/provisioning.rs`, `crates/yggdrasil-server/src/ui_phones.rs`
- Modify: `crates/yggdrasil-ui/src/lib.rs`, `src/app.rs` (rotte), `src/layout.rs` (voce «Telefoni» nel gruppo Telefonia, voce di piattaforma «Provisioning»), `src/pages/mod.rs`, `src/server/mod.rs`, `src/pages/security.rs` (servizio e regola nuovi), `src/pages/extensions.rs` (telefoni assegnati, in sola lettura, con `Phones: Elenco`), `crates/yggdrasil-server/src/ui_auth.rs` (`UI_PAGES`, `UI_SERVER_FNS`), `crates/yggdrasil-server/src/lib.rs`
- Test: `crates/yggdrasil-server/tests/ui_phones.rs` (Mongo), `crates/yggdrasil-server/tests/ui_routes_declared.rs`, `crates/yggdrasil-ui/tests/no_raw_controls.rs`

**Interfaces:**
- Consumes: Task 8 (servizio e tipi), Task 2 (`MODELS`, `Mac::display`).
- Produces: `yggdrasil_ui::phones` con almeno `PAGE_TITLE = "Telefoni"`, `TAB_PHONES = "Telefoni"`, `TAB_UNKNOWN = "Sconosciuti"`, `TAB_SETTINGS = "Impostazioni"`, `NOT_CONFIGURED = "Il provisioning non è ancora configurato dalla piattaforma"`, `ROTATE_CONFIRM` (spiega i 7 giorni di grazia), `ROTATE_IMMEDIATE = "Disattiva subito il vecchio URL"`, `PLAIN_HTTP_WARNING`, `HOW_TO_CONNECT` (opzione 66 del DHCP o URL scritto nel telefono), le etichette dei quattro avvisi di `PhoneWarning`, `fn format_mac(&str) -> String`, `fn parse_mac(&str) -> Result<String, &'static str>`, `fn validate_label(&str)`, `fn validate_resync(&str) -> Result<u32, &'static str>`, `const VENDORS`, `const MODELS: [(&str /*vendor*/, &str /*model*/); 17]` (copia del catalogo: un test nel server verifica che coincida con `yggdrasil_telephony::provisioning::MODELS`). Permessi in `ui_phones.rs`: `PHONES_ELENCO`, `PHONES_LETTURA`, `PHONES_SCRITTURA`.

- [x] **Step 1: Scrivere e committare per primi** `yggdrasil-ui/src/phones.rs` e i tipi di `server/phones.rs` (commit `feat: testi condivisi dei telefoni`): il Task 10 parte da qui.
- [x] **Step 2: Scrivere i test falliti** (`ui_phones.rs`):
  - `/acme/admin/phones` 200 per l'amministratore, 403 senza `Phones`;
  - creazione e modifica dalla pagina dedicata con la stessa validazione della REST (interno pieno: stesso testo);
  - il select dell'interno elenca solo interni con posti liberi e marca le postazioni;
  - l'HTML della pagina del telefono non contiene la password né il token; l'anteprima è mascherata;
  - la scheda Impostazioni mostra l'URL e «Copia» solo con `Scrittura`; la rotazione chiede conferma e l'opzione immediata;
  - «Aggiungi» dalla scheda Sconosciuti precompila MAC, produttore e modello;
  - `/platform/admin/provisioning`: salvataggio con validazione; attivare l'HTTP in chiaro passa da un dialogo di conferma con avviso rosso;
  - pagina Sicurezza: compaiono «Provisioning dei telefoni» nella scheda Reti e «Scansione del provisioning» nella scheda Blocchi;
  - pagina dell'interno: elenco dei telefoni assegnati solo con `Phones: Elenco`;
  - `catalog_copy_matches_the_domain`.
- [x] **Step 3: Eseguire** sotto lucchetto `… --test ui_phones`, poi `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-server --test ui_routes_declared` e `… -p yggdrasil-ui --test no_raw_controls`. Atteso: FAIL.
- [x] **Step 4: Implementare** con Data Grid, Tabs, Dialog, Select e Code Block di rust-ui (§12 della spec), MAC formattato `80:5e:c0:aa:16:01`, toast Sonner per gli esiti.
- [x] **Step 5: Eseguire i test.** Atteso: PASS. Screenshot chiaro e scuro a 1440 e a 390 delle tre schede, della pagina del telefono e della pagina di piattaforma, guardati; correggere quello che si taglia o esce dalla scheda.
- [x] **Step 6: Commit** `feat: pannello dei telefoni e del provisioning`.
- [x] Step 7: Merge di task10-prov (TUI): una sola definizione dei concetti comuni, minor della review del Task 10, test e commit del merge.

### Task 10: TUI

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/phones.rs`, `crates/yggdrasil-tui/src/ui/provisioning.rs`, `crates/yggdrasil-server/src/tui_channel/phones.rs`, `crates/yggdrasil-tui/tests/render_phones.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs` (operazioni e nomi), `crates/yggdrasil-tui/src/ui/mod.rs`, `crates/yggdrasil-tui/src/ui/security.rs` (riga `prov_scan` e servizio nuovo), `crates/yggdrasil-server/src/tui_channel/dispatch.rs`, `crates/yggdrasil-server/src/tui_channel/mod.rs`
- Test: `crates/yggdrasil-tui/tests/render_phones.rs`, `crates/yggdrasil-server/tests/tui_channel.rs`

**Interfaces:**
- Consumes: Task 8 (servizio), Task 9 Step 1 (`yggdrasil_ui::phones`).
- Produces: `Op::PhonesList`, `PhoneGet { mac }` (con l'anteprima mascherata), `PhoneCreate { input }`, `PhoneUpdate { mac, input }`, `PhoneDelete { mac }`, `ProvisioningGet`, `ProvisioningSet { input }`, `ProvisioningRotate { immediate: bool }`, `ProvisioningUnknownList`, `ProvisioningUnknownDelete { mac }`, `PlatformProvisioningGet`, `PlatformProvisioningSet { input }`; nomi `phones_list`, `phone_get`, … in `Op::name`. Le operazioni del tenant passano da `require_tenant(&t, PHONES_…)` e usano `user.user_id` per l'audit. La risposta di `PhonesList` (`[{mac, model, extension, last_fetch_at}]`) è la forma testuale di `--raw` per la prova.

- [x] **Step 1: Scrivere i test falliti:** render dell'elenco, del dettaglio con l'anteprima mascherata e dell'avviso «non configurato»; la rotazione chiede lo slug digitato; l'HTTP in chiaro chiede conferma; in `tui_channel.rs` ogni operazione passa dal servizio del Task 8 con gli stessi permessi e messaggi, e nessuna risposta contiene la password o il token senza `Scrittura`.
- [x] **Step 2: Eseguire** `TMPDIR=$PWD/target/tmp timeout -s KILL 900 cargo test -p yggdrasil-tui --test render_phones`, poi sotto lucchetto `… -p yggdrasil-server --test tui_channel`. Atteso: FAIL.
- [x] **Step 3: Implementare** con i testi di `yggdrasil-ui/src/phones.rs`.
- [x] **Step 4: Eseguire i test,** più `… -p yggdrasil-tui --test render_security`. Atteso: PASS.
- [x] **Step 5: Commit** `feat: telefoni e provisioning nella TUI`.

### Task 11: Prova end-to-end 16o e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh` (sezione `16o` dopo la 16n; sezione 21 con i permessi del certificato di prova se servono), `packaging/test/sipp/run.sh` (sottocomandi `prov-ca` e `prov-get`), `packaging/install-test.sh` (operazioni nuove di `recordings_js`), `packaging/README.md` (provisioning, opzione 66, reverse proxy e log di `/_prov/`), `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`

**Interfaces:**
- Consumes: tutto.
- Produces:
  - `run.sh prov-ca <pem in base64 su una riga>`: scrive `/work/ca.pem` (i container SIPp non montano `/relay`).
  - `run.sh prov-get <nome> <url> [user-agent]`: con `python3` e `ssl.create_default_context(cafile="/work/ca.pem")` (per `http://` senza TLS), niente reindirizzamenti seguiti; stampa `status <codice>`, una riga `header <nome>: <valore>` per intestazione, poi `body` e il corpo; codice d'uscita 0 se la richiesta è avvenuta.
  - `recordings_js`: operazioni `telefoni-ruoli` (in acme il ruolo `solo-telefoni-lettura` con `Phones: Lettura` e l'utente `tecnico`; l'utente `senza-telefoni` senza `Phones`), `stato-tenant` con argomento `<slug>:<active|suspended>`, `prov-registri` (tutte le voci di `audit_log` di acme e di `platform_audit`, una per riga).

- [x] **Step 1: Scrivere la sezione 16o** con la preparazione e i 19 casi del §16 della spec:
  - configurazione `direct_tls` di breve durata su `0.0.0.0` (`https_port = 8443`, `http_port = 8080`), certificato firmato dalla CA della sezione 4 con `IP:$PBX_IP` fra i nomi alternativi, ripristino con `restore_on_exit` come `restore_16m_config`;
  - interni `190`, `191` (acme) e `290` (beta); telefoni Yealink T54W `80:5E:C0:AA:16:01` → 190 e Snom D785 `00:04:13:AA:16:02` → 191; un telefono di beta per il caso 5;
  - caso 3: SIPp registra 190 con utente e password estratti dal file scaricato (scenario `register.xml`) e chiama 191;
  - caso 7: dal container alt, 10 richieste con un token inventato → blocco `prov_scan` con ambito `web` in `security_bans`; il token giusto riceve 403; lo sblocco REST rimette 200;
  - caso 19: sospensione e riattivazione con `stato-tenant` (attendere al massimo 5 s: lo stato si legge per richiesta).
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0 e 16o verde.
- [x] **Step 4: Lo stesso su `alpine-3.22`.** Atteso: exit 0 e 16o verde.
- [x] **Step 5: Eseguire i test per crate, uno alla volta, più clippy e fmt.** Atteso: 0 falliti e nessun container rimasto.
- [x] **Step 6: Aggiornare README, roadmap, JOURNAL e STATE** con esiti, limiti reali (nessun telefono fisico: prova a mano nel report del mattino) e i Ruling di questo piano.
- [x] **Step 7: Commit** `test: prova end-to-end del provisioning dei telefoni`.

### Task 12: Correzioni della revisione finale

- [x] **Step 1: I-1** — 403 «Provisioning solo in HTTPS» per ogni `/_prov` sul listener HTTP che non trova la rotta, test in `serve.rs`
- [x] **Step 2: I-2** — `Debug` a mano che maschera il token in `ProvisioningView` e `ProvisioningSettingsView`, `Cache-Control: no-store` su `PUT /{slug}/provisioning`
- [x] **Step 3: I-3** — le select di `PhoneFields` tengono la scelta dopo un errore
- [x] **Step 4: I-4** — `PUT /platform/security/access` senza `provisioning` tiene il valore salvato, test in `security_api.rs`
- [x] **Step 5: I-5** — `refresh_lock` fra `rebuild_index`, `refresh_tenant` e `save_platform`
- [x] **Step 6: Suite, clippy, fmt e commit**

---

## Ruling del piano

1. Ruling: in `direct_tls` il listener HTTPS marca le richieste come `ClientScheme::Https` con un campo `tls_listener` nello stato di `client_addr_layer`, e il listener HTTP serve `/_prov/` invece del solo reindirizzamento — oggi lo schema è `Http` anche sull'HTTPS (spec §5 lo dà per disponibile) e il listener HTTP non vede `/_prov/`, quindi senza questo cambio nessun file si servirebbe e il 403 del §9.2 non sarebbe possibile — se la firma di `run_with_asterisk` cambia ancora in futuro, il parametro `plain_app` va riportato.
2. Ruling: il controllo dello schema HTTP viene prima della validazione del token — un token arrivato in chiaro non si elabora, nessun oracolo e nessun evento (coerente con il §9.4) — costo: chi sbaglia schema non scopre se il token è giusto finché non passa in HTTPS.
3. Ruling: lo stato del tenant (attivo o sospeso) si legge da `tenants` a ogni richiesta con un token noto, e l'indice dei token si ricostruisce all'avvio, a ogni rotazione o salvataggio e ogni 60 s — la sospensione oggi avviene solo nel ripristino dei backup e dalla prova con `mongosh`, fuori dal servizio dei telefoni; agganciare ogni punto sarebbe fragile — costo: una lettura MongoDB per richiesta valida (limitata a 60 al minuto per IP) e fino a 60 s di ritardo dopo un ripristino che cambia il token.
4. Ruling: il token di un tenant sospeso dà 404 **senza** evento `prov_scan` — i telefoni di un cliente sospeso continuano a risincronizzarsi e bloccherebbero l'IP dell'ufficio — costo: chi conosce un token di un tenant sospeso non viene contato, ma non ottiene nulla.
5. Ruling: il token precedente è valido solo finché `previous_until` non è passato, verificato anche in `TokenIndex::lookup` e non solo alla ricostruzione — l'indice può essere vecchio fino a 60 s — costo nullo.
6. Ruling: il contatore dei MAC sconosciuti per IP usa la finestra della regola `prov_scan` (10 minuti predefiniti) — la spec dice «nella finestra» senza dire quale — se serve una finestra separata, è un campo in più nelle impostazioni.
7. Ruling: lo scaricamento rifiutato per le reti del tenant si salva nel telefono come `last_refused {at, ip}` e compare nella pagina del telefono — la spec parla di «pagina dell'interno», ma il dato è del telefono e la pagina dell'interno mostra i telefoni — costo: un campo in più nel documento.
8. Ruling: l'anteprima si genera da un profilo con la password `********` e il token `<token>` già sostituiti, non mascherando il file vero — un cerca-e-sostituisci mancherebbe le forme con escape XML — costo nullo.
9. Ruling: il test «nessuna rotta nuda» della spec (§10.3) diventa un inventario `PublicRoute` in `yggdrasil-acl` con un test che ne fissa l'insieme esatto (`/healthz` e `/_prov/`) — oggi un test del genere per le rotte REST non esiste: esistono solo l'inventario della UI e le `PermissionDeclaration` per rotta — costo: chi aggiunge una rotta pubblica deve aggiornare il test, ed è voluto.
10. Ruling: la sotto-operazione `prov-get` usa `python3` e la CA passa come argomento base64 (`prov-ca`) — l'immagine SIPp non ha `curl` e i container SIPp non montano `/relay` — se si preferisce `curl`, va aggiunto al `Dockerfile` con versione fissata.
11. Ruling: il ruolo `tenant-admin` riceve `Phones: Scrittura` solo con la migrazione del seed versione 7, non anche in `tenant_admin()` della versione 1 — così fanno tutti i moduli aggiunti dopo la Fase 0, e la migrazione gira anche sui tenant nuovi — costo nullo.
12. Ruling: «`--raw` restituisce la sezione Telefoni in forma testuale» vale come risposta JSON dell'operazione `PhonesList` sul canale grezzo — `--raw` oggi è un passaggio diretto del protocollo, non una stampa per sezioni — costo: il test legge JSON invece di righe di testo.
13. Ruling: i fusi orari non nella tabella del Task 1 usano la differenza da UTC (Yealink) o `GMT` (Snom) — i produttori usano codici propri e un fuso mancante non deve impedire il file — costo: l'ora legale di quei fusi può essere sbagliata sul telefono fino al pezzo 2.
14. Ruling: il valore di Yealink è tagliato a 99 caratteri dopo la pulizia — la spec dice «si limita la lunghezza» senza un numero; 99 sta sotto i limiti noti dei campi di testo Yealink e sopra il nome di un interno — costo: un nome più lungo appare troncato sul display.
15. Ruling: l'errore del limite per interno usa lo stesso testo anche quando si abbassa `max_devices` («L'interno 101 ha già 2 telefoni su 1: …») — la spec chiede «lo stesso messaggio» e il numero vero aiuta chi legge — costo nullo.
16. Ruling: `insta` entra come dipendenza di sviluppo di `yggdrasil-telephony` con la versione esatta che scrive `cargo add`, e `quick-xml` 0.41.0 (già nel `Cargo.lock`) per verificare l'XML — la spec chiede snapshot `insta` e XML ben formato — costo: due crate in più solo nei test.
