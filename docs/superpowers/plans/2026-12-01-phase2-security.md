# Sicurezza: firewall applicativo, rilevamento delle intrusioni, controllo dell'hardening (Fase 2, pezzo 7) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** proteggere SIP e pannello web con reti fidate e bloccate, accesso per servizio, rilevamento delle intrusioni in stile fail2ban con blocchi su SIP (ACL di Asterisk) e HTTP (middleware), regole d'accesso per interno, IP del client affidabile dietro proxy, controllo dell'hardening (`yggdrasil check-security`, pagina e TUI) e audit di piattaforma. Tutto con REST, web e TUI, e con la prova SIPp su Asterisk reale.

**Architecture:**
- Il dominio (reti CIDR, zone, precedenza, impostazioni, blocchi) sta in `yggdrasil-telephony/src/security.rs`, nel DB di controllo: `platform_config` `_id: "security"` e la collezione `security_bans`.
- `config_gen` scrive in `pjsip.conf` la sezione `[ygg-firewall] type = acl` e le righe `deny`/`permit` degli interni con «Reti ammesse». Il reload passa per il meccanismo ARI attuale. I reload dovuti ai blocchi sono distanziati di almeno 5 s.
- Il server ha un modulo `security/`:
  - un'istantanea in memoria per il middleware HTTP;
  - il lettore in coda di `security.log`;
  - il rilevatore con i contatori in memoria;
  - la gestione dei blocchi e la loro scadenza;
  - la risoluzione DNS dei trunk;
  - i controlli dell'hardening come funzioni pure.
- `ClientAddr` nasce in un middleware unico per i tre modi d'esposizione. `X-Forwarded-For` si legge solo da un proxy fidato.

**Tech Stack:** Rust, Axum, Leptos/rust-ui, ratatui, MongoDB, Asterisk 22.11 (`res_pjsip_acl`, `res_security_log`, canale `security` di `logger.conf`), SIPp.

**Spec:** `docs/superpowers/specs/2026-12-01-phase2-security-design.md`

## Global Constraints

- **Git**
  - Branch `feat/phase2-security`.
  - Commit in italiano, senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`); grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings` puliti.
- **Test**
  - Mai `cargo test` sull'intera workspace: un crate o un file di test alla volta (`-p <crate>`, `--test <file>`).
  - Mai `cargo test` in background, mai due suite insieme, mai due comandi cargo nello stesso comando.
  - Ogni comando cargo con `TMPDIR=$PWD/target/tmp`. Ogni test con MongoDB (testcontainers) sotto `flock target/tmp/testcontainers.lock` e con `RUST_TEST_THREADS=4`, per esempio: `TMPDIR=$PWD/target/tmp RUST_TEST_THREADS=4 flock target/tmp/testcontainers.lock cargo test -p yggdrasil-server --test security_api`.
  - Zero container testcontainers rimasti a fine task (`docker ps -a` pulito). Negli agenti in parallelo nessun test con testcontainers.
- **Privilegi:** il servizio resta senza privilegi (`NoNewPrivileges`, nessuna capability); `packaging/yggdrasil.service` e lo script OpenRC non cambiano. Nessuna regola nftables o iptables.
- **Log e audit:** nessun numero di telefono, nessuna password e nessun `AccountID` SIP in log, audit, eventi o `security_bans`. Gli IP sì.
- **UI:** solo componenti e blocchi rust-ui, a tutta larghezza; niente controlli nativi. Testi, etichette e validazioni condivisi con la TUI stanno nel crate `yggdrasil-ui` (`src/security.rs`), come `src/recordings.rs` del pezzo 6. Screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Prestazioni:** il controllo HTTP e quello del rilevatore sono ricerche in memoria. Nessuna query MongoDB per richiesta.
- **Valori**

  | Voce | Valore |
  |---|---|
  | documento delle impostazioni | `platform_config`, `_id: "security"` (DB di controllo) |
  | zone | `fidata`, `bloccata` |
  | nota di una rete | facoltativa, al massimo 200 caratteri |
  | reti per voce | CIDR IPv4 o IPv6; un IP singolo vale `/32` o `/128` |
  | zone implicite | `127.0.0.0/8` e `::1/128` fidati; IP degli host dei trunk fidati con prefisso pieno |
  | servizi | `sip`, `web_tenant`, `web_piattaforma`; accesso `tutti` o `solo_fidate`, predefinito `tutti` |
  | precedenza | vince il prefisso più lungo; a parità vince `fidata`; un blocco di un IP vale un `/32` o `/128` bloccato |
  | regola `sip_password` | soglia 5, finestra 10 min; ×4 (cioè 20) per un IP con `SuccessfulAuth` nelle ultime 24 h |
  | regola `sip_scan` | soglia 3 account distinti, finestra 10 min, solo `InvalidAccountID` |
  | regola `web_login` | soglia 10, finestra 10 min |
  | durata del blocco | base 1 h (da 1 min a 7 giorni); raddoppia se ribloccato entro la memoria delle recidive; massimo 7 giorni (da 1 h a 30 giorni) |
  | memoria delle recidive | 24 h dalla fine del blocco precedente (da 1 h a 30 giorni) |
  | ambiti di un blocco | `sip`, `web`, `tutti`; automatici: `sip_*` → `sip`, `web_login` → `web`; manuale predefinito `tutti` |
  | collezione dei blocchi | `security_bans`, indice TTL su `purge_at` = fine + 30 giorni |
  | blocchi nell'ACL SIP | al massimo 2000, i più recenti |
  | distanza fra reload dovuti a blocchi | almeno 5 s |
  | nuova risoluzione DNS dei trunk | ogni 10 min |
  | eventi in memoria | ultimi 500 |
  | `trusted_proxies` predefinito | `["127.0.0.1/32", "::1/128"]` |
  | risposta HTTP bloccata | `403`, testo «Accesso non consentito da questa rete» |
  | errore anti-chiusura | «questa modifica bloccherebbe il tuo accesso da <IP>; aggiungi prima la tua rete alle fidate» |
  | «Reti ammesse» di un interno | al massimo 20 CIDR |
  | password SIP debole | meno di 12 caratteri, oppure uguale al numero dell'interno |
  | audit di piattaforma | `platform_audit`: `{at, user, action, subject, ip}`; azioni `security.network.add`, `security.network.remove`, `security.access.set`, `security.ban.add`, `security.ban.remove`, `security.settings.set` |
- **Scelte del piano** (la spec le lascia aperte; ognuna è marcata «(scelta del piano)» dove si applica)
  - Soglie da 1 a 1000, finestre da 1 a 1440 minuti, al massimo 1000 reti nell'elenco.
  - Le reti non hanno id: la chiave è la rete normalizzata (`10.0.0.0/8`). Due voci con la stessa rete sono rifiutate. La REST la riceve con `/` codificato (`10.0.0.0%2F8`).
  - Host dei trunk impliciti: gli host di tutti i trunk approvati per IP e di tutti i trunk con registrazione, perché in entrambi i casi il provider manda INVITE.
  - Il lettore di `security.log` fa polling ogni 1 s e parte dalla fine del file: gli eventi scritti a servizio fermo non contano.
  - La rotazione è copia-e-svuota (`log_file.rs`): quando il file si accorcia, il lettore finisce di leggere `security.log.1` dall'offset salvato, poi riparte da 0.
  - Il servizio scrive lo stato del rilevamento nel documento `platform_config` `_id: "security_runtime"`, letto da `yggdrasil check-security`. Il documento contiene `updated_at`, `no_new_privs`, `uid`, `detector_running`, `security_log_read_at`, `security_module_loaded`, `acl_truncated` e `unresolved_trunks` (nomi DNS, nessun numero). Si scrive all'avvio e poi al massimo una volta al minuto.
  - `check-security` prende l'URI di MongoDB da `MONGODB_URI` oppure, se manca, dalla riga `MONGODB_URI=` di `yggdrasil.env` nella cartella di `--config`.
  - Il controllo anti-chiusura non vale per la TUI sul socket locale: non c'è IP, ed è la via di recupero.
  - Il wizard `/setup` e le server function `/api/platform_*` contano come `web_piattaforma`; le altre `/api/*` come `web_tenant`.
  - `trusted_proxies` fuori da `behind_proxy` è un errore di configurazione.
  - Il controllo 6 è un errore se tutte e tre le regole sono spente, un avviso se lo è almeno una.
  - Il controllo 1, dietro proxy con `trusted_proxies` predefinito e `bind_addr` non di loopback, è un avviso: il proxy è su un altro host e `X-Forwarded-For` verrebbe ignorato.
- **Piano:** spuntare ogni casella appena il passo è fatto, sul piano nel checkout principale.

## Ordine e parallelismo (nota per l'esecutore)

- Il Task 1 è il cancello: nessun altro task parte prima che sia chiuso.
- Il Task 2 va da solo: tutti gli altri ne usano i tipi.
- Il Task 3 (telefonia e supervisore) e il Task 4 (server HTTP) sono indipendenti: possono girare in parallelo, in worktree separati. Il Task 3 non usa testcontainers; i test Mongo del Task 4 aspettano il merge e girano poi sotto `flock`.
- Il Task 5 e il Task 6 possono girare in parallelo dopo il Task 4. Toccano moduli diversi di `security/`: il Task 5 `seclog.rs`, `detector.rs`, `bans.rs`, `acl_refresh.rs` e `trunk_dns.rs`; il Task 6 `check.rs` e `main.rs`. I test con testcontainers si eseguono uno alla volta dopo il merge.
- Il Task 7 va dopo il 5 e il 6.
- Il Task 8 (web) e il Task 9 (TUI) dopo il Task 7, in parallelo e in worktree separati. Il file condiviso `yggdrasil-ui/src/security.rs` (testi) e `server/security.rs` (tipi e server function) li scrive il Task 8 come primo passo e li committa prima che il Task 9 parta.
- Il Task 10 alla fine.

## Review Focus

1. **IPv4 dentro IPv6:** con un socket dual-stack il peer arriva come `::ffff:203.0.113.7`. Atteso: lo si tratta come `203.0.113.7` per reti, blocchi, contatori e audit (test nel Task 2 e nel Task 4).
2. **`X-Forwarded-For` sporco:** spazi, voci vuote, `unknown`, IPv6 fra parentesi con porta, più proxy fidati in catena. Atteso: si salta quello che non è un IP; se non resta un IP valido vale il peer; mai un 500 (test nel Task 4).
3. **Chiusura fuori per strade laterali:** l'amministratore aggiunge una rete *bloccata* che contiene il suo IP, oppure toglie la rete fidata da cui lavora con `web_piattaforma` a `solo_fidate`, oppure si blocca a mano. Atteso: tutti rifiutati con il messaggio anti-chiusura; dalla TUI le stesse operazioni passano (test nel Task 7).
4. **Riavvio con blocchi attivi:** il servizio si riavvia con blocchi attivi e altri scaduti mentre era fermo. Atteso: l'ACL generata all'avvio contiene solo quelli attivi, il middleware li applica subito, la scadenza dei rimanenti arriva all'ora giusta (test nel Task 5).
5. **Log di sicurezza che manca o riparte:** all'avvio `security.log` non esiste ancora (Asterisk fermo), oppure Asterisk si riavvia, oppure il file è vecchio di giorni. Atteso: il lettore aspetta senza errori, non rilegge eventi vecchi e non crea blocchi fantasma (test nel Task 5).

---

### Task 1: Prova su Asterisk reale (cancello del piano)

**Files:**
- Create:
  - `packaging/test/sipp/spike-security/`, sul modello di `spike-recordings/`: `run.sh`, `inside.sh`, `Dockerfile`, `pjsip.conf`, `logger.conf`, `extensions.conf` e un UA minimo (riuso di `spike.py` del pezzo 6);
  - `docs/progress/tasks/2026-12-01-prova-sicurezza.md`.
- Modify: la spec, sezione nuova «Scostamenti decisi in esecuzione», solo se la prova cambia il design.

- [x] **Step 1: ACL globale.** `[ygg-firewall] type = acl` con `deny` sull'IP di un telefono. Verificare che REGISTER e INVITE siano rifiutati prima dell'autenticazione, e registrare la risposta di Asterisk (403 o nessuna). Un secondo IP non toccato si registra.
- [x] **Step 2: Ordine delle regole.** Verificare con `deny=0.0.0.0/0`, `permit=10.0.0.0/8`, `deny=10.1.2.3/32` che vinca l'ultima regola che combacia, nell'ordine del prefisso crescente. Stessa cosa con IPv6 (`::/0`).
- [x] **Step 3: Reload senza cadute.** Una chiamata collegata fra due IP non bloccati. Durante la chiamata si aggiunge un `deny` per un terzo IP e si ricarica `res_pjsip.so` via ARI (`PUT /asterisk/modules/res_pjsip.so`). Atteso: la chiamata resta su e il terzo IP è rifiutato.
- [x] **Step 4: 2000 voci.** Generare 2000 `deny` di `/32` e misurare il reload: il criterio è meno di 1 s, senza chiamate cadute. Scrivere il tempo misurato.
- [x] **Step 5: ACL per endpoint.** Un endpoint con `deny = 0.0.0.0/0.0.0.0`, `deny = ::/0` e `permit` di una rete. Verificare che una richiesta da un'altra rete sia rifiutata e quale evento produca (`FailedACL`). Registrare se l'evento porta `ACLName`, e con che valore, per l'ACL globale e per quella dell'endpoint.
- [x] **Step 6: Log di sicurezza.** `logger.conf` con `security.log => security`. Registrare:
  - le righe reali di password errata, account inesistente, ACL globale, ACL dell'endpoint e autenticazione riuscita;
  - i nomi degli eventi (`ChallengeResponseFailed` o `InvalidPassword`, `InvalidAccountID`, `FailedACL`, `SuccessfulAuth`);
  - il formato di `RemoteAddress` (IPv4 e IPv6, UDP e TCP);
  - il modo del file creato da Asterisk non root (atteso 0600);
  - che `res_security_log.so` sia caricato con `autoload = yes`, e come si legge via ARI (`GET /asterisk/modules/res_security_log.so`).
  Copiare le righe in `crates/yggdrasil-server/tests/fixtures/security/` (file `asterisk22-security.log`) per i test del Task 5.
- [x] **Step 7: Rotazione.** Con copia-e-svuota (come `log_file.rs`): Asterisk continua a scrivere nello stesso file senza riaprirlo, e il file svuotato riprende da offset 0.
- [x] **Step 8: Scrivere gli esiti nel documento.** Per ogni caso che fallisce, scegliere la riserva più vicina alla spec e annotarla. Fermarsi solo se manca anche la riserva.
- [x] **Step 9: Commit** `test: prova della sicurezza su Asterisk reale`

### Task 2: Dominio — reti, zone, impostazioni, blocchi

**Files:**
- Create: `crates/yggdrasil-telephony/src/security.rs`
- Modify: `crates/yggdrasil-telephony/src/lib.rs`; `crates/yggdrasil-telephony/src/extension.rs` (campo `allowed_networks: Vec<String>` con `serde(default)`, validazione in `validation.rs`).
- Test: `crates/yggdrasil-telephony/tests/security.rs`

**Interfaces:**
- Produces (tutti `pub` in `yggdrasil_telephony::security`):
  - `struct Cidr { addr: IpAddr, prefix: u8 }`:
    - `parse(&str) -> Result<Cidr, CidrError>`: un IP senza prefisso vale `/32` o `/128`; l'indirizzo è normalizzato alla rete, per cui `10.1.2.3/8` diventa `10.0.0.0/8`;
    - `host(IpAddr) -> Cidr`;
    - `contains(IpAddr) -> bool`;
    - `Display` per il testo normalizzato;
    - serde come stringa.
  - `fn canonical_ip(IpAddr) -> IpAddr`, che trasforma `::ffff:a.b.c.d` in IPv4. La usano tutti i confronti.
  - `enum Zone { Trusted, Blocked }`, serde `fidata`/`bloccata`. `struct NetworkEntry { network: Cidr, zone: Zone, note: Option<String> }`.
  - `enum Service { Sip, WebTenant, WebPlatform }`, serde `sip`/`web_tenant`/`web_piattaforma`. `enum Access { All, TrustedOnly }`, serde `tutti`/`solo_fidate`, predefinito `All`. `struct ServiceAccess { sip, web_tenant, web_platform: Access }`.
  - `enum RuleId { SipPassword, SipScan, WebLogin }`, serde `sip_password`/`sip_scan`/`web_login`. `struct RuleSettings { enabled: bool, threshold: u32, window_min: u32 }`.
  - `struct SecuritySettings { networks: Vec<NetworkEntry>, access: ServiceAccess, sip_password, sip_scan, web_login: RuleSettings, ban_base_s: u64, ban_max_s: u64, recidive_s: u64 }` con `Default` uguale ai valori della tabella. `validate(&self) -> Result<(), SecurityError>` controlla limiti, note, reti duplicate e numero di voci.
  - `enum BanScope { Sip, Web, All }`, serde `sip`/`web`/`tutti`. `enum BanRule { SipPassword, SipScan, WebLogin, Manual }`, serde con `manuale`. `BanScope::covers_sip()` e `covers_web()`.
  - `struct Ban { id: ObjectId, ip: String, rule: BanRule, scope: BanScope, start: DateTime, end: DateTime, purge_at: DateTime, recidive: u32, by: Option<String> }`.
  - `enum Verdict { Trusted, Blocked, Neutral }`; `fn verdict(ip: IpAddr, networks: &[NetworkEntry], implicit_trusted: &[Cidr], banned: bool) -> Verdict`, con la precedenza della tabella. Un IP fidato con `banned` resta `Trusted`.
  - `fn admitted(ip, service: Service, access: &ServiceAccess, networks, implicit_trusted, banned) -> bool`. Con `solo_fidate`, per `web_*` gli host dei trunk non contano come fidati; per `sip` sì (spec §1 e §10.2): `implicit_trusted` lo passa il chiamante.
  - `fn ban_duration(base_s, max_s, recidive: u32) -> u64` = `min(base_s · 2^recidive, max_s)`, senza overflow.
  - DB: `SECURITY_SETTINGS_ID = "security"`, `BANS_COLLECTION = "security_bans"`, `load_settings(control) -> Result<SecuritySettings, _>` (documento assente → `Default`), `save_settings(control, &SecuritySettings)`, `insert_ban`, `lift_ban(control, id, now) -> Result<Option<Ban>, _>` (porta `end` a `now`), `active_bans(control, now) -> Vec<Ban>` (dalla più recente), `last_ban(control, ip, scope) -> Option<Ban>`, `ban_history(control, since) -> Vec<Ban>`.
  - `SECURITY_MIGRATIONS: MigrationSet`, owner `yggdrasil-security`, versione 1, per il DB di controllo. Crea gli indici di `security_bans`: TTL su `purge_at` con `expireAfterSeconds: 0`, `(ip, scope, end)` ed `end`. Crea l'indice `at` di `platform_audit`. Il `down` li rimuove.
  - `MAX_ALLOWED_NETWORKS = 20`; `validate_allowed_networks(&[String]) -> Result<Vec<Cidr>, ExtensionError>`.

- [x] **Step 1: Scrivere i test falliti:**
  - `cidr_parses_v4_v6_and_bare_ips`
  - `cidr_normalizes_to_the_network`
  - `cidr_rejects_bad_prefix_and_garbage`
  - `mapped_v6_is_treated_as_v4`
  - `longest_prefix_wins_and_trusted_wins_ties`: `/32` bloccato dentro `/16` fidato è `Blocked`; `/32` fidato dentro `/8` bloccato è `Trusted`
  - `ban_never_overrides_trusted`
  - `loopback_is_always_trusted`
  - `trunk_hosts_do_not_open_trusted_only_web`
  - `ban_duration_doubles_up_to_the_max`
  - `settings_default_matches_the_spec`
  - `settings_limits_are_enforced`
  - `duplicate_networks_are_rejected`
  - `note_over_200_chars_is_rejected`
  - `old_extension_documents_read_without_allowed_networks`
  - `allowed_networks_over_20_are_rejected`
  - `bans_round_trip_and_active_filters_by_end` (Mongo)
  - `security_migrations_create_ttl_index` (Mongo)
- [x] **Step 2: Eseguire `cargo test -p yggdrasil-telephony --test security`, sotto `flock`: FAIL**
- [x] **Step 3: Implementare** in `security.rs`, solo con `std` per i CIDR (scelta del piano: nessuna dipendenza nuova).
- [x] **Step 4: Eseguire i test: PASS.** Poi `cargo test -p yggdrasil-telephony --test extension`.
- [x] **Step 5: Commit** `feat: dominio della sicurezza (reti, zone, blocchi)`

### Task 3: Generazione — ACL SIP, reti ammesse, log di sicurezza

In parallelo con il Task 4.

**Files:**
- Create: `crates/yggdrasil-telephony/src/config_gen_security.rs`
- Modify:
  - `crates/yggdrasil-telephony/src/config_gen.rs`:
    - `generate_config_at` legge le impostazioni, i blocchi attivi con ambito `sip`/`tutti` e gli host dei trunk risolti, poi aggiunge la sezione ACL dopo `pjsip_header()`;
    - `pjsip_extension` aggiunge le righe dell'endpoint.
  - `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs`: in `logger.conf`, la riga `<cartella di asterisk.log>/security.log => security`.
  - `crates/yggdrasil-asterisk-supervisor/src/supervisor.rs`: `rotate_log` ruota anche `security.log` con `LOG_MAX_BYTES`.
  - `crates/yggdrasil-asterisk-supervisor/src/config.rs`: `security_log_path(log_file: &Path) -> PathBuf`.
  - `crates/yggdrasil-ari/src/client.rs`: `module_loaded(&self, name: &str) -> Result<bool, AriError>` (`GET /asterisk/modules/{name}`, 404 → `false`).
- Test: `crates/yggdrasil-telephony/tests/config_gen_security.rs`, i test di `asterisk_config.rs`, `crates/yggdrasil-ari/tests/`.

**Interfaces:**
- Consumes: il Task 2.
- Produces:
  - `pub const FIREWALL_ACL = "ygg-firewall"`;
  - `pub const MAX_ACL_BANS: usize = 2000`;
  - `pub struct AclInput { settings: SecuritySettings, sip_bans: Vec<IpAddr>, trunk_ips: Vec<IpAddr> }`;
  - `pub fn render_firewall_acl(&AclInput) -> (String, AclStats { bans_written: usize, bans_dropped: usize })`: le voci sono ordinate per prefisso crescente; le fidate, gli host dei trunk e il loopback diventano `permit` dopo i `deny`, secondo gli esiti del Task 1;
  - `pub fn endpoint_acl_lines(&[Cidr]) -> String`: vuota se la lista è vuota;
  - `pub async fn resolve_trunk_hosts(hosts: &[String]) -> ResolvedHosts { ips: BTreeSet<IpAddr>, unresolved: Vec<String> }`: un IP letterale passa com'è; un nome si risolve con `tokio::net::lookup_host` e un timeout di 2 s per nome (scelta del piano); un nome che non si risolve dà un `warn` e resta fuori;
  - `pub async fn load_acl_input(mongo, now) -> Result<(AclInput, ResolvedHosts), TelephonyError>`;
  - `pub fn trunk_hosts(tenants) -> Vec<String>`, con gli host dei trunk approvati per IP e di quelli con registrazione.

- [x] **Step 1: Scrivere i test falliti:**
  - `empty_settings_write_no_deny`
  - `blocked_network_and_active_ban_become_deny`
  - `trusted_only_sip_denies_all_then_permits_trusted_loopback_and_trunks`
  - `entries_are_ordered_by_increasing_prefix`
  - `trusted_exception_inside_blocked_network_is_permitted_after`
  - `web_only_bans_stay_out_of_the_sip_acl`
  - `acl_keeps_the_2000_most_recent_bans`
  - `extension_with_allowed_networks_gets_deny_all_and_permits`
  - `extension_without_allowed_networks_is_unchanged`
  - `ip_literal_trunk_host_needs_no_dns`
  - `unresolvable_trunk_host_is_left_out`
  - `logger_conf_enables_the_security_channel` (supervisore)
  - `security_log_is_rotated_like_asterisk_log` (supervisore)
  - `module_loaded_maps_404_to_false` (ARI)
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare** secondo gli esiti del Task 1 (ordine delle regole, sintassi IPv6, nome dell'ACL).
- [x] **Step 4: Eseguire i test: PASS.** Poi, uno alla volta: `cargo test -p yggdrasil-telephony --test config_gen`, `cargo test -p yggdrasil-asterisk-supervisor`, `cargo test -p yggdrasil-ari`.
- [x] **Step 5: Commit** `feat: ACL SIP generata e canale di sicurezza di Asterisk`

### Task 4: IP del client, istantanea e firewall HTTP

In parallelo con il Task 3.

**Files:**
- Create:
  - `crates/yggdrasil-server/src/security/mod.rs`;
  - `crates/yggdrasil-server/src/security/client_ip.rs`;
  - `crates/yggdrasil-server/src/security/snapshot.rs`;
  - `crates/yggdrasil-server/src/security/firewall.rs`.
- Modify:
  - `config.rs`: `trusted_proxies: Option<Vec<String>>` in `ServerSection`; `Config.trusted_proxies: Vec<Cidr>`; errore `ServerConfigError::TrustedProxiesOutsideProxyMode` e `InvalidTrustedProxy { value }`.
  - `proxy.rs`: `trust_forwarded_headers` diventa `client_addr_layer`. `ClientAddr` vale in tutti e tre i modi; `ClientScheme` si legge da `X-Forwarded-Proto` solo con un peer fidato.
  - `serve.rs`: lo strato è applicato in tutti i modi; `run_direct_tls` usa `into_make_service_with_connect_info::<SocketAddr>()`.
  - `tenant.rs`: `AppState.security: crate::security::SecurityShared`.
  - `main.rs`: in `placeholder_app` lo strato `http_firewall` sta dentro quello di `ClientAddr`, cioè è aggiunto prima. Si aggiunge `apply_pending(control, &SECURITY_MIGRATIONS)` accanto a `migrate_tenants`. Si costruisce l'istantanea iniziale prima di servire.
  - Gli `AppState` dei test (`tests/common`).
- Test: `crates/yggdrasil-server/tests/proxy.rs` (esteso), `crates/yggdrasil-server/tests/security_firewall.rs`, `tests/config.rs`.

**Interfaces:**
- Consumes: il Task 2.
- Produces:
  - `pub fn client_ip(peer: IpAddr, xff: Option<&str>, trusted: &[Cidr]) -> IpAddr`, pura: con un peer non fidato vale il peer; altrimenti si legge da destra a sinistra saltando i fidati e vince il primo IP non fidato; tutto passa per `canonical_ip`.
  - `pub struct FirewallSnapshot { networks, access, implicit_trusted_sip: Vec<Cidr>, web_bans: HashSet<IpAddr> }`, con `web_admitted(&self, ip, Service) -> bool` e `sip_admitted(&self, ip) -> bool`.
  - `#[derive(Clone)] pub struct SecurityShared`, con `Arc` interni:
    - `snapshot() -> Arc<FirewallSnapshot>` e `replace(FirewallSnapshot)` (`std::sync::RwLock<Arc<_>>`, scelta del piano);
    - `runtime: Arc<Mutex<RuntimeStatus>>`, con `RuntimeStatus { detector_running, security_log_read_at, security_module_loaded, acl_truncated, unresolved_trunks, trunk_ips }`, aggiornato dai Task 3-5;
    - `trusted_proxies: Arc<Vec<Cidr>>`.
  - `pub async fn rebuild_snapshot(state: &AppState) -> Result<(), ServiceError>`: legge impostazioni e blocchi attivi con ambito `web`/`tutti`, più gli IP dei trunk da `runtime`.
  - `pub fn service_of(path: &str) -> Option<Service>`: `None` per `HEALTH_PATH`, `/pkg/`, `/fonts/`, `/app_components/`, `/brand/`, sempre raggiungibili; `WebPlatform` per `/platform…`, `/setup…` e `/api/platform_*`; `WebTenant` per il resto.
  - `pub async fn http_firewall(State<AppState>, Request, Next) -> Response`: risponde 403 con `yggdrasil_ui::security::NETWORK_FORBIDDEN`.

- [x] **Step 1: Scrivere i test falliti:**
  - `direct_http_sets_client_addr_from_the_peer`
  - `direct_tls_sets_client_addr_from_the_peer`
  - `xff_from_untrusted_peer_is_ignored`
  - `xff_is_walked_right_to_left_skipping_trusted_proxies`
  - `xff_garbage_falls_back_to_the_peer`: spazi, voci vuote, `unknown`, `[2001:db8::1]:443`
  - `mapped_v6_peer_is_canonicalized`
  - `trusted_proxies_outside_behind_proxy_is_a_config_error`
  - `trusted_proxies_default_is_loopback`
  - `blocked_network_gets_403_with_the_generic_text`
  - `web_ban_blocks_http_but_sip_ban_does_not`
  - `trusted_only_platform_admits_trusted_and_refuses_others`
  - `health_and_assets_stay_reachable_when_trusted_only`
  - `platform_server_fns_count_as_platform`
  - `snapshot_is_rebuilt_after_a_change` (Mongo)
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: Eseguire, uno alla volta, i file di test toccati: PASS.** Quelli con Mongo sotto `flock`.
- [x] **Step 5: Commit** `feat: IP del client affidabile e firewall HTTP`

### Task 5: Rilevamento delle intrusioni e blocchi

In parallelo con il Task 6.

**Files:**
- Create in `crates/yggdrasil-server/src/security/`:
  - `seclog.rs`: parser e lettore in coda;
  - `detector.rs`: contatori e decisioni, puro;
  - `bans.rs`: blocchi, recidive, scadenza;
  - `acl_refresh.rs`: rigenerazione distanziata;
  - `trunk_dns.rs`: risoluzione ogni 10 min.
- Modify:
  - `login.rs` e `platform_auth.rs`: segnalano il fallimento con l'IP in `tenant_login`, `ui_tenant_login`, `platform_login` e `ui_platform_login`, solo per `InvalidCredentials`. La TUI (`tui_channel/session.rs`) non segnala.
  - `main.rs` / `lifecycle.rs`: avvio dei task. Il lettore parte solo in modalità normale con Asterisk configurato.
- Test:
  - `crates/yggdrasil-server/tests/security_detection.rs`, con le righe reali del Task 1 in `tests/fixtures/security/`;
  - `crates/yggdrasil-server/tests/security_bans.rs`, con Mongo.

**Interfaces:**
- Consumes: i Task 2, 3 e 4.
- Produces:
  - `pub enum SecEventKind { BadPassword, UnknownAccount, FailedAclGlobal, FailedAclEndpoint, SuccessfulAuth }`. `pub struct SecEvent { kind, ip: IpAddr, account_hash: u64 }`. L'`AccountID` diventa subito un hash in memoria (`std::hash::DefaultHasher`) e non si salva mai.
  - `pub fn parse_security_line(&str) -> Option<SecEvent>`. Usa i nomi degli eventi e il formato `RemoteAddress` (`IPV4/UDP/1.2.3.4/5060`) confermati dal Task 1. Distingue `FailedACL` dal campo `ACLName` oppure, se manca, dalla riserva del Task 1.
  - `pub async fn run_security_log_reader(path: PathBuf, tx: mpsc::Sender<SecEvent>, shared: SecurityShared, cancel)`:
    - polling 1 s, partenza dalla fine;
    - file mancante: attende;
    - file accorciato: legge il resto di `<path>.1` dall'offset salvato, poi riparte da 0;
    - inode nuovo: riparte da 0;
    - aggiorna `security_log_read_at`.
  - `pub struct Detector`, con `observe(&mut self, obs: Observation, now: Instant, snap: &FirewallSnapshot, settings: &SecuritySettings) -> Outcome`:
    - `Observation` è `Sip(SecEvent)` oppure `WebLogin(IpAddr)`;
    - `Outcome` è uno fra `Counted`, `IgnoredTrusted`, `IgnoredGlobalAcl`, `Remembered` (per `SuccessfulAuth`), `Ban { rule: BanRule, scope: BanScope }`;
    - finestre scorrevoli per `(RuleId, IpAddr)`;
    - `sip_scan` conta gli `account_hash` distinti;
    - `FailedAclEndpoint` conta per `sip_password`;
    - `FailedAclGlobal` non conta;
    - ×4 per un IP con `SuccessfulAuth` nelle ultime 24 h;
    - dopo un `Ban` il contatore dell'IP si azzera.
  - `pub fn recent_events(&self) -> Vec<EventRow>`, al massimo 500. `EventRow { at, source: "sip"|"web", rule: Option<RuleId>, ip, outcome }`.
  - `pub async fn report_login_failure(state: &AppState, ip: IpAddr)`: non blocca la risposta e non fallisce mai il login.
  - `pub async fn apply_ban(state, ip, rule: BanRule, scope: BanScope, duration_s: Option<u64>, by: Option<String>, now) -> Result<Option<Ban>, ServiceError>`:
    - `None` se l'IP è fidato (reti fidate, loopback o host di un trunk risolto);
    - la recidiva si calcola con `last_ban(ip, scope)`, se la fine precedente cade entro `recidive_s`;
    - poi ricostruisce l'istantanea e chiama `AclRefresher::request()` se l'ambito copre SIP.
  - `pub async fn lift_ban(state, id) -> Result<Option<Ban>, ServiceError>`.
  - `pub async fn run_ban_expiry(state, cancel)`: dorme fino alla prossima `end` fra i blocchi attivi, poi ricostruisce e rigenera. Si risveglia con un `Notify` a ogni blocco nuovo.
  - `pub struct AclRefresher`, con `request()` che accorpa e rispetta almeno 5 s dall'ultimo reload dovuto a blocchi. Il reload usa `services::regenerate_and_reload`. Aggiorna `acl_truncated` con `AclStats`.
  - `pub async fn run_trunk_dns(state, cancel)`: ogni 10 min ripete `resolve_trunk_hosts`. Se gli IP cambiano: aggiorna `runtime.trunk_ips` e `unresolved_trunks`, rigenera, e toglie i blocchi automatici attivi sugli IP risolti.

- [x] **Step 1: Scrivere i test falliti:**
  - `parses_the_real_asterisk_22_lines` (fixture del Task 1)
  - `remote_address_v4_v6_udp_tcp`
  - `account_id_never_leaves_the_parser`: nessun campo stringa con l'account in `SecEvent`
  - `five_bad_passwords_ban_sip_for_one_hour`
  - `successful_auth_multiplies_the_threshold_by_four`
  - `three_distinct_unknown_accounts_ban_for_scan`
  - `same_unknown_account_three_times_does_not_ban_for_scan`
  - `global_failed_acl_does_not_count`
  - `endpoint_failed_acl_counts_as_password`
  - `trusted_ip_is_counted_as_ignored_never_banned`
  - `window_slides_and_old_attempts_expire`
  - `disabled_rule_never_bans`
  - `ten_web_login_failures_ban_web_only`
  - `events_keep_the_last_500`
  - `reader_starts_at_end_and_waits_for_missing_file`
  - `reader_survives_copy_and_truncate_rotation_without_losing_lines`
  - `reader_restarts_on_a_new_inode`
  - `recidive_doubles_within_memory_and_resets_after` (Mongo)
  - `ban_duration_is_capped_at_max` (Mongo)
  - `trunk_ip_is_never_banned_and_existing_auto_ban_is_lifted` (Mongo)
  - `bans_survive_restart_and_expired_ones_are_skipped` (Mongo)
  - `expiry_reopens_access_and_regenerates` (Mongo)
  - `ban_reloads_are_at_least_5s_apart` (con `tokio::time::pause`)
  - `failed_logins_are_reported_with_the_client_ip` (Mongo; tenant, piattaforma, form e server function)
  - `tui_login_failures_are_not_counted` (Mongo)
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare.** I test puri girano senza Mongo; quelli con Mongo sotto `flock`.
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-server --test security_detection`, poi `--test security_bans` e `--test login`: PASS**
- [x] **Step 5: Commit** `feat: rilevamento delle intrusioni e blocchi automatici`

### Task 6: Controllo dell'hardening e `yggdrasil check-security`

In parallelo con il Task 5.

**Files:**
- Create: `crates/yggdrasil-server/src/security/check.rs`
- Modify:
  - `crates/yggdrasil-server/src/main.rs`: sottocomando `check-security` accanto a `tui`, con `--config`. All'avvio del servizio: una riga `error!` per ogni controllo in errore, senza fermare l'avvio; poi la scrittura di `security_runtime`.
  - `crates/yggdrasil-server/src/security/mod.rs`: `write_runtime(state)`, all'avvio e poi al massimo una volta al minuto.
- Test: `crates/yggdrasil-server/tests/security_check.rs`

**Interfaces:**
- Consumes: i Task 2 e 4 (`RuntimeStatus`); le costanti del Task 3 (`MAX_ACL_BANS`).
- Produces:
  - `pub enum CheckLevel { Ok, Warning, Error }`, serde `ok`/`avviso`/`errore`. `pub struct CheckResult { id: u8, level, title: String, remedy: String }`.
  - `pub struct CheckInput`, con:
    - `mode`, `bind_addr`, `trusted_proxies_custom: bool`;
    - `http_conf_bindaddr: Option<String>`, `manager_enabled: Option<bool>`;
    - `file_modes: Vec<(PathBuf, Option<u32>)>`;
    - `asterisk_running: bool`, `runtime: Option<RuntimeStatus>`, `runtime_age_s: Option<u64>`;
    - `settings: SecuritySettings`;
    - `weak_passwords: Vec<(String, u32)>` (tenant, conteggio);
    - `platform_initialized: bool`;
    - `no_new_privs: Option<bool>`, `uid: Option<u32>`;
    - `acl_truncated: bool`, `unresolved_trunks: Vec<String>`.
  - `pub fn run_checks(&CheckInput) -> Vec<CheckResult>`: i dieci controlli del §6 della spec nell'ordine della spec, più l'avviso dell'ACL troncata (§10.5) e quello dei trunk non risolti (§10.3). Titoli e rimedi stanno in `yggdrasil_ui::security::CHECK_TEXTS`.
  - `pub fn is_weak_password(number: &str, password: &str) -> bool`.
  - `pub async fn gather_in_process(state: &AppState, config: &Config) -> CheckInput`, per la pagina e la TUI: usa lo stato in memoria.
  - `pub async fn gather_cli(config: &Config, mongo: &MongoContext) -> CheckInput`, per la CLI: usa `security_runtime`. Se il documento manca o è più vecchio di 5 min (scelta del piano), i controlli 5, 6 e 10 sono avvisi con «servizio non in esecuzione: non verificabile».
  - `pub fn render_report(&[CheckResult]) -> String`, una riga per controllo con l'esito e il rimedio. Codice d'uscita 0 senza errori, 1 con almeno un errore, 2 per una configurazione illeggibile o per MongoDB non raggiungibile.

- [x] **Step 1: Scrivere i test falliti:**
  - `direct_http_on_public_address_is_an_error`
  - `direct_http_on_loopback_is_ok`
  - `behind_proxy_with_default_proxies_on_public_bind_warns`
  - `ari_bound_elsewhere_than_loopback_is_an_error`
  - `ami_enabled_is_an_error`
  - `world_readable_config_is_an_error`
  - `security_channel_missing_or_stale_is_an_error_when_asterisk_runs`
  - `all_rules_off_is_an_error_some_off_warns`
  - `weak_passwords_are_counted_per_tenant_without_names`
  - `platform_access_all_with_trusted_networks_warns`
  - `uninitialized_platform_is_an_error`
  - `running_as_root_or_without_no_new_privs_is_an_error`
  - `truncated_acl_and_unresolved_trunks_warn`
  - `exit_code_is_1_only_with_errors`
  - `cli_without_runtime_reports_unverifiable_as_warnings` (Mongo)
  - `cli_reads_mongodb_uri_from_the_env_file` (Mongo)
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-server --test security_check`: PASS**
- [x] **Step 5: Commit** `feat: controllo dell'hardening e comando check-security`

### Task 7: Servizi, REST e audit di piattaforma

**Files:**
- Create:
  - `crates/yggdrasil-server/src/services/security.rs`;
  - `crates/yggdrasil-server/src/services/platform_audit.rs`;
  - `crates/yggdrasil-server/src/security/rest.rs`.
- Modify:
  - `main.rs` (`placeholder_app`): `.merge(security::rest::router(state.clone()))`;
  - `services/extensions.rs`: `ExtensionOptions.allowed_networks: Option<Vec<String>>` (assente: resta com'è) in `apply_options`;
  - il modulo REST degli interni: campo facoltativo `allowed_networks`.
- Test: `crates/yggdrasil-server/tests/security_api.rs`, `crates/yggdrasil-server/tests/extensions.rs` (esteso)

**Interfaces:**
- Consumes: i Task 2, 4, 5 e 6.
- Produces:
  - `services::platform_audit`: `PLATFORM_AUDIT_COLLECTION = "platform_audit"`; `record(control, user, action, subject, ip: Option<IpAddr>)`; `list(control)`. Una voce `PlatformAuditEntry { at, user, action, subject, ip: Option<String> }`; il soggetto è la rete, l'IP o il nome del servizio, mai una password.
  - In `services::security`, con `ctx = PlatformCtx { admin: PlatformAdminId, ip: Option<IpAddr> }`; `ip` è `None` dalla TUI:
    - `networks(state) -> NetworksView { entries, implicit: Vec<ImplicitNetwork { network, reason }> }`;
    - `add_network(state, ctx, NetworkEntry)` e `remove_network(state, ctx, network: &str)`;
    - `access(state)` e `set_access(state, ctx, ServiceAccess)`;
    - `bans(state, history: bool) -> Vec<Ban>`;
    - `add_ban(state, ctx, ip: &str, duration_s: u64, scope: BanScope)`, con durata da 60 s a 30 giorni (scelta del piano);
    - `remove_ban(state, ctx, id)`;
    - `events(state) -> Vec<EventRow>`;
    - `settings(state)` e `set_settings(state, ctx, RulesInput)`, che tocca solo regole e durate, non reti e accesso;
    - `check(state) -> Vec<CheckResult>`.
  - Ogni scrittura fa, in ordine: `validate`; il controllo anti-chiusura `would_lock_out(ip, &new_settings, snap) -> bool`, sul servizio `WebPlatform` e solo con `Some(ip)`; il salvataggio; l'audit; la ricostruzione dell'istantanea; la rigenerazione se cambia l'ACL SIP.
  - `ServiceError::LockOut { ip }` → 409 con `yggdrasil_ui::security::lockout_message(ip)`. Un blocco manuale di un IP fidato → 422 con `yggdrasil_ui::security::BAN_TRUSTED_REFUSED`.
  - REST sotto `authenticate_platform_admin`, con `ClientAddr` dalla richiesta:
    - `GET` e `POST /platform/security/networks`; `DELETE /platform/security/networks/{network}`;
    - `GET` e `PUT /platform/security/access`;
    - `GET /platform/security/bans?history=true`; `POST /platform/security/bans`; `DELETE /platform/security/bans/{id}`;
    - `GET /platform/security/events`;
    - `GET` e `PUT /platform/security/settings`;
    - `GET /platform/security/check`.

- [x] **Step 1: Scrivere i test falliti:**
  - `security_routes_need_a_platform_session`
  - `tenant_session_gets_401`
  - `add_and_remove_network_are_audited_with_ip`
  - `duplicate_network_is_422`
  - `implicit_zones_are_listed_read_only_with_reason`
  - `trusted_only_platform_without_own_network_is_refused_with_the_message`
  - `adding_a_blocked_network_with_own_ip_is_refused`
  - `removing_the_trusted_network_in_use_is_refused`
  - `manual_ban_of_own_ip_is_refused`
  - `tui_has_no_lockout_check`
  - `manual_ban_of_trusted_ip_is_refused`
  - `manual_ban_defaults_to_all_scopes_and_is_audited`
  - `unban_reopens_http_at_once`
  - `settings_out_of_range_are_422`
  - `settings_change_is_audited_without_values_in_subject` (scelta del piano: il soggetto è `regole`)
  - `automatic_bans_are_not_audited`
  - `events_endpoint_has_no_account_ids`
  - `check_endpoint_returns_the_list`
  - `extension_allowed_networks_round_trip_and_absent_keeps_value`
  - `extension_allowed_networks_regenerates_pjsip`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-server --test security_api`, poi `--test extensions`, sotto `flock`: PASS**
- [x] **Step 5: Commit** `feat: servizi e REST della sicurezza con audit di piattaforma`

### Task 8: Pannello web

In parallelo con il Task 9, dopo lo Step 1. Lo Step 1 crea i file condivisi con la TUI.

**Files:**
- Create:
  - `crates/yggdrasil-ui/src/security.rs`: testi e validazioni condivisi;
  - `crates/yggdrasil-ui/src/server/security.rs`: tipi di vista, server function, `SecurityBackend`;
  - `crates/yggdrasil-ui/src/pages/security.rs`;
  - `crates/yggdrasil-server/src/ui_security.rs`.
- Modify:
  - `yggdrasil-ui/src/lib.rs`, `server/mod.rs`, `server/manage.rs` (`ManageBackend.security: SecurityBackend`);
  - `app.rs`: rotta `/platform/admin/security`;
  - il menu di piattaforma;
  - `pages/extensions.rs`: campo «Reti ammesse» nelle opzioni;
  - `server/extensions.rs`: `ExtensionSettingsInput.allowed_networks: Option<String>`, una rete per riga. `None` lascia il valore salvato; una stringa vuota svuota la lista (scelta del piano);
  - `crates/yggdrasil-server/src/ui_auth.rs`: `UiPage` `/platform/admin/security` (`PlatformSession`) e le `UiServerFn` `/api/platform_security_*`;
  - `ui_manage.rs` e `ui_extensions.rs`.
- Test:
  - `crates/yggdrasil-ui/tests/` (funzioni pure di `security.rs`);
  - `crates/yggdrasil-server/tests/ui_security.rs`;
  - `tests/ui_server_fn_access.rs` e `tests/ui_routes_declared.rs` (estesi).

**Interfaces:**
- Consumes: il Task 7.
- Produces, in `yggdrasil_ui::security`, condivisi con la TUI:
  - le costanti di testo:
    - `NETWORK_FORBIDDEN = "Accesso non consentito da questa rete"`;
    - `BAN_TRUSTED_REFUSED`;
    - `INVALID_NETWORK`;
    - `CONFIRM_TRUSTED_ONLY` (avviso e conferma per «solo fidate»);
  - `fn lockout_message(ip: &str) -> String` con il testo esatto della spec;
  - le etichette: `ZONES`, `SERVICES`, `RULES`, `OUTCOMES` e `CHECK_LEVELS`;
  - `CHECK_TEXTS: [(u8, &str, &str); 12]` (id, titolo, rimedio);
  - `fn parse_network(text) -> Result<String, &'static str>`, che normalizza e accetta solo `std`;
  - `fn parse_networks_lines(text) -> Result<Vec<String>, &'static str>`, al massimo 20;
  - `fn duration_label(seconds) -> String`, per esempio «1 h», «2 giorni».
- Un test di `yggdrasil-server` (`ui_and_domain_agree_on_networks`) confronta `parse_network` con `Cidr::parse` su una tabella di 20 casi, come `FEATURES_CONF_TEXT` nel pezzo 6.
- Pagina: quattro schede Reti, Blocchi, Eventi e Controllo, con i contenuti del §8 della spec. Le impostazioni del rilevamento stanno nella scheda Blocchi. Lo sblocco è un clic con conferma. Il pulsante «Ricontrolla» rilegge il controllo.

- [x] **Step 1: Scrivere `yggdrasil-ui/src/security.rs` e `server/security.rs` (tipi e firme delle server function) con i loro test puri, e committare** `feat: testi condivisi della sicurezza`. Da qui il Task 9 può partire.
- [x] **Step 2: Scrivere i test falliti:**
  - `security_page_renders_for_platform_admin`
  - `security_page_is_forbidden_to_tenant_sessions`
  - `networks_tab_shows_implicit_zones_read_only`
  - `trusted_only_asks_confirmation`
  - `lockout_error_shows_the_message_with_the_ip`
  - `bans_tab_unbans_with_one_click`
  - `manual_ban_form_validates_ip_and_duration`
  - `events_tab_shows_outcomes_without_accounts`
  - `check_tab_lists_levels_and_recheck_button`
  - `extension_options_show_allowed_networks_and_validate`
  - `ui_and_domain_agree_on_networks`
- [x] **Step 3: Eseguire i test: FAIL**
- [x] **Step 4: Implementare con i soli componenti rust-ui, a tutta larghezza.**
- [x] **Step 5: Eseguire `cargo test -p yggdrasil-ui`, poi `cargo test -p yggdrasil-server --test ui_security` e i due file estesi, uno alla volta: PASS**
- [x] **Step 6: Screenshot chiaro e scuro, a 1440 e a 390,** in `target/tmp/ui-shots-sec/`, con la demo locale, e guardarli.
- [x] **Step 7: Commit** `feat: pagina Sicurezza della piattaforma e reti ammesse degli interni`

### Task 9: TUI

In parallelo con il Task 8, dopo il suo Step 1.

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/security.rs`
- Modify:
  - `crates/yggdrasil-tui/src/protocol.rs`: le `Op` di piattaforma `PlatformSecurityNetworks`, `PlatformSecurityNetworkAdd { entry }`, `PlatformSecurityNetworkRemove { network }`, `PlatformSecurityAccessSet { access }`, `PlatformSecurityBans { history }`, `PlatformSecurityBanAdd { ip, duration_s, scope }`, `PlatformSecurityBanRemove { id }`, `PlatformSecurityEvents`, `PlatformSecuritySettingsSet { input }` e `PlatformSecurityCheck`, tutte con `is_platform() == true`;
  - `ui/mod.rs` e `shell.rs`: la voce «Sicurezza» nel menu di piattaforma;
  - `ui/extensions.rs`: il campo «Reti ammesse» nel form;
  - `crates/yggdrasil-server/src/tui_channel/dispatch.rs`: ogni `Op` chiama la stessa funzione di `SecurityBackend`, con `ip: None`.
- Test: `crates/yggdrasil-tui/tests/` (o `#[cfg(test)]` nel modulo, come `platform_trunks.rs`), `crates/yggdrasil-server/tests/tui_channel.rs` (esteso)

**Interfaces:**
- Consumes: il Task 7 e i file dello Step 1 del Task 8.

- [x] **Step 1: Scrivere i test falliti:**
  - `security_menu_only_for_platform`
  - `networks_list_and_add_remove`
  - `bans_list_and_unban`
  - `events_are_read_only`
  - `check_renders_levels`
  - `extension_form_edits_allowed_networks`
  - `dispatch_security_ops_need_platform_session`
  - `tui_can_restrict_access_without_lockout_check`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-tui`, poi `cargo test -p yggdrasil-server --test tui_channel` sotto `flock`: PASS**
- [x] **Step 5: Commit** `feat: sicurezza nella TUI`

### Task 10: Prova end-to-end e documenti

**Files:**
- Create: gli scenari in `packaging/test/sipp/`: `register-badpass.xml` e `register-unknown.xml`, sul modello di `register.xml`.
- Modify:
  - `packaging/test/in-container-test.sh` (sezione `16m`);
  - `packaging/README.md`;
  - `docs/roadmap.md`;
  - `docs/progress/JOURNAL.md`;
  - `docs/progress/STATE.md`.

- [x] **Step 1: Scrivere la sezione 16m** con gli 11 casi del §9 della spec. Usare `SIPP_PHONE_IP` come IP da bloccare, `SIPP_ALT_IP` come secondo IP pulito e `SIPP_PROVIDER_IP` per la chiamata che sopravvive al reload. Il caso 6, dietro proxy, usa un `X-Forwarded-For` falsificato da un peer non fidato. Il caso 9 imposta la durata base a 1 minuto. Il caso 10 richiede l'exit 0 di `yggdrasil check-security --config /etc/yggdrasil/config.toml`, oppure solo gli avvisi attesi, elencati nello script. Il caso 11 forza la rotazione con un `security.log` gonfiato oltre 10 MiB. In più, `grep` del log del servizio, di `security_bans` e di `platform_audit`: nessun `AccountID` di prova e nessuna password.
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0 e sezione 16m verde.
- [x] **Step 4: Lo stesso su `alpine-3.22`.**
- [x] **Step 5: Eseguire i test per crate, uno alla volta, più clippy e fmt.** Atteso: 0 falliti e nessun container rimasto.
- [x] **Step 6: Aggiornare README, roadmap, JOURNAL e STATE** con esiti, limiti reali e le scelte del piano. Aggiungere anche la chiusura del pezzo 6, unito in `develop` il 2026-12-01.
- [x] **Step 7: Commit** `test: prova end-to-end della sicurezza`
