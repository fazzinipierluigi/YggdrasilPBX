# Applicazioni di chiamata (Fase 2, pezzo 3) — piano di implementazione

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** libreria di audio per tenant (caricamento WAV/MP3 con conversione in Rust, registrazione dal telefono, suoni di sistema italiani), destinazioni componibili, IVR, ring group, code complete con operatori che entrano ed escono, follow-me; da REST, pannello web e TUI, con il percorso nel registro chiamate.

**Architecture:** dominio in `yggdrasil-telephony` (audio, IVR, ring group, code estese, follow-me, destinazioni, grafo dei riferimenti, generazione della configurazione); la decisione a runtime resta nel dialplan e nello stato di Asterisk (AstDB, `persistentmembers`), con una copia in MongoDB; `yggdrasil` agisce su Asterisk solo via ARI (context di controllo come `ygg-astdb`, mai AMI). Servizi in `yggdrasil-server/src/services/`, poi REST, server function della UI e TUI sopra gli stessi servizi.

**Tech Stack:** Rust 2024, MongoDB, Asterisk 22 (dialplan, PJSIP, ARI, `app_queue`, `res_musiconhold`), crate Rust di decodifica e ricampionamento scelte nel Task 1, Leptos 0.8 + rust-ui, ratatui, SIPp nei test di installazione.

**Spec:** `docs/superpowers/specs/2026-11-16-phase2-call-apps-design.md`

## Global Constraints

- Nessuna chiamata dipende da `yggdrasil` acceso: IVR, ring group, code, follow-me, `*45`/`*46`/`*21` decisi nel dialplan e nello stato di Asterisk; unica eccezione la registrazione di un audio dal telefono (`*77`).
- Niente binari esterni (sox, ffmpeg, lame) né pacchetti installati sull'host; conversione audio in Rust dentro `yggdrasil`, che compila nella build statica dei rilasci.
- Niente AMI: `manager.conf` resta `enabled = no`; azioni su Asterisk solo via ARI (canale `Local` in un context di controllo, come `ygg-astdb`).
- Audio: WAV (PCM 8/16/24 bit, qualsiasi frequenza, mono/stereo) e MP3; massimo 20 MB e 10 minuti; uscita WAV 8 kHz 16 bit mono `{nome}.wav` e 16 kHz `{nome}.sln16`; originale non conservato; file per tenant in una cartella persistente fuori da `<data_dir>/versions/asterisk/<versione>/data`, percorso nato solo da identificatori validati.
- Suoni di sistema: Asterisk core sounds `it` e `en` (formati `wav` e `g722`) e musica d'attesa standard dentro il tarball firmato di Asterisk, versione fissata in `asterisk-build/versions.env`, licenza verificata e documentata; lingua per tenant `it` (predefinita) | `en`.
- Destinazioni: `extension` | `queue` | `ivr` | `ring_group` | `sound` | `hangup` | `external`; documenti esistenti validi senza migrazione; il formato accoglie `voicemail` (pezzo 5) senza migrazione.
- Giri chiusi fra IVR, ring group, code e follow-me rifiutati in scrittura; riferimenti spariti saltati con `warn` in generazione, mai una chiamata senza destinazione; limite di 20 salti per chiamata nel dialplan.
- Uscite esterne (destinazione `external`, membri esterni dei ring group, passi esterni del follow-me): IVR, ring group e rotta in entrata hanno `external_class` obbligatoria se hanno un'uscita esterna, senza predefinito; il follow-me usa la classe dell'interno; classe mancante = uscita rifiutata, mai «tutte le rotte».
- Identità sulle uscite esterne: numero del chiamante originale se il trunk ha `accepts_foreign_cli = true` (predefinito `false`, documenti esistenti migrati a `false`), altrimenti numero dell'interno (follow-me) o `caller_id` della rotta in uscita.
- Numeri interni facoltativi di IVR e ring group nello stesso spazio di interni e code, unici su tutti.
- Codici: `*77`+codice (registra audio, solo interni con `can_record_sounds`), `*45`+coda / `*45` (entra/esce), `*46` (pausa/ripresa su tutte), `*21` (follow-me); nessuna collisione con `*11`/`*12`.
- Stato del follow-me attivo e degli operatori entrati/in pausa: AstDB decide, MongoDB tiene la copia; la generazione semina AstDB solo dove la chiave manca; chiave assente e nessuna copia = non attivo / fuori.
- Migrazione: `mobile.mode = After{seconds}` → follow-me attivo con squillo iniziale `seconds` e un passo esterno verso il cellulare senza conferma; `Together` invariato; versione nuova in `TELEPHONY_MIGRATIONS`.
- Permessi: moduli nuovi `Sounds`, `Ivr`, `RingGroups` (Elenco vede, Scrittura modifica); code e operatori con `Queues`; follow-me con `Extensions`; lingua con il permesso attuale delle impostazioni del tenant (`Cdr`); ruoli predefiniti aggiornati come per i moduli esistenti.
- Nomi generati con le regole anti-collisione di `config_gen.rs` (identificatori senza `-`, slug senza `_`, nomi lunghi accorciati con hash).
- UI solo con componenti del registro rust-ui (guardia `no_raw_controls`; caricamento con `input` `type="file"`, `attachment`, `progress`, installati con `packaging/ui/rust-ui-add.sh`); `ListGrid`, `EditPageHeader`, `Toast`; tutta larghezza; screenshot chiaro/scuro a 1440 e 390 guardati. Testi e validazioni condivisi web/TUI in `crates/yggdrasil-ui/src/`.
- Dopo modifiche a `crates/yggdrasil-ui/` rilanciare `packaging/ui/build-site.sh` prima di cargo; mai due cargo in parallelo; suite `cargo test --workspace` verde e `cargo clippy --workspace --all-targets -- -D warnings` pulito.
- Nessun `unwrap`/`expect`/`panic!` nel codice di produzione; testi in italiano con accenti; commit in italiano senza trailer né attribuzione; nessun push.

## Review Focus

1. File caricato non valido (non audio, MP3 troncato, WAV a 32 bit float o con 6 canali, 0 secondi, oltre 10 minuti, nome con `../`): errore sul campo, nessun file parziale su disco, l'audio precedente con lo stesso nome resta intatto — test in Task 1.
2. Riavvio di Asterisk o rigenerazione di `queues.conf` con operatori entrati e in pausa, follow-me attivato da `*21`: lo stato sopravvive; MongoDB vuoto per quella chiave non lo cancella — test in Task 6 e Task 7.
3. IVR con composizione diretta dove un'opzione è l'inizio di un interno (opzione `1`, interno `101`), e cifre dopo il timeout: l'esito è quello documentato (attesa 2 s fra le cifre), mai un salto alla destinazione sbagliata — test in Task 5.
4. Cancellazione di un elemento usato (audio in un IVR, IVR in una rotta, ring group in un follow-me, classe usata come `external_class`): rifiutata in scrittura con l'elenco di chi lo usa; documento rimasto a mano con il riferimento sparito → salto con `warn`, la chiamata va avanti — test in Task 3 e Task 5.
5. Uscita esterna da un elemento senza `external_class` valida o verso un numero che la classe non permette (per esempio internazionale): chiamata chiusa con il passaggio nel registro, nessun tentativo su un trunk — test in Task 5 e Task 11.

---

### Task 1: Dominio — audio e conversione

**Files:**
- Create: `crates/yggdrasil-telephony/src/sound.rs`, `crates/yggdrasil-telephony/src/sound_convert.rs`, `crates/yggdrasil-telephony/tests/sound.rs`, fixture audio piccole in `crates/yggdrasil-telephony/tests/fixtures/sounds/`
- Modify: `crates/yggdrasil-telephony/src/lib.rs`, `crates/yggdrasil-telephony/src/migrations.rs` (indici), `crates/yggdrasil-telephony/Cargo.toml`, `Cargo.toml` del workspace (dipendenze)

**Interfaces:**
- Produces: `Sound {name, description, duration_ms: u32, origin: SoundOrigin::{Uploaded, Recorded, Pending}, phone_code: Option<String>, created_at, updated_at}` in collezione `sounds` (indice unico su `phone_code` quando presente); `create_sound`, `find_sound`, `list_sounds`, `update_sound` (descrizione, codice), `delete_sound`; `convert(bytes: &[u8]) -> Result<Converted{wav8k: Vec<u8>, sln16: Vec<u8>, duration_ms: u32}, TelephonyError>`; `store_sound_files(dir: &Path, name: &str, converted: &Converted) -> Result<(), TelephonyError>` (scrittura atomica di entrambi, mai uno solo); `sound_dir(base: &Path, slug: &str) -> PathBuf`; costanti `MAX_SOUND_BYTES = 20 * 1024 * 1024`, `MAX_SOUND_MS = 600_000`; errore `SoundInUse(Vec<String>)` (riempito dal Task 3).

- [x] **Step 1: Scegli le crate** di decodifica (WAV, MP3) e ricampionamento: licenze compatibili con il progetto, Rust puro, compilano con la build statica di `packaging/build-release.sh`; annota la scelta nel report.
- [x] **Step 2: Test (falliscono):** WAV 44.1 kHz stereo 16 bit e MP3 44.1 kHz → `wav8k` con header RIFF PCM 8000 Hz mono 16 bit e `sln16` grezzo 16 kHz, durata ±20 ms; WAV 8 kHz mono già nel formato giusto → campioni invariati; WAV 24 bit accettato; rifiutati: file non audio, MP3 troncato a metà (errore, non panico), WAV float 32 bit, più di 2 canali, 0 campioni, oltre `MAX_SOUND_MS`, oltre `MAX_SOUND_BYTES` (Review Focus 1); nome con `../` o `/` rifiutato da `validate_identifier`; `store_sound_files` con errore di scrittura simulato non lascia file `.tmp` né sostituisce i file esistenti; CRUD con codice telefono duplicato rifiutato; codice solo 1-4 cifre.
- [x] **Step 3:** FAIL.
- [x] **Step 4: Implementa** (decodifica in streaming con limite di campioni prima di allocare tutto; mixaggio in mono per media dei canali; scrittura atomica con file temporaneo nella stessa cartella e `rename`).
- [x] **Step 5:** `cargo test -p yggdrasil-telephony --test sound` + clippy → PASS; build di rilascio statica di prova (`packaging/build-release.sh` o il controllo equivalente già usato) → PASS.
- [x] **Step 6: Commit** `feat: libreria di audio con conversione in Rust`.

### Task 2: Asterisk — suoni di sistema, musica d'attesa, moduli e lingua

**Files:**
- Modify: `asterisk-build/versions.env`, `asterisk-build/container-build.sh` (moduli e suoni nel tarball), `asterisk-build/check-closure.sh` se serve, `asterisk-build/README.md`, `crates/yggdrasil-asterisk-supervisor/src/asterisk_config.rs` (`musiconhold.conf` di base, cartella persistente degli audio), `crates/yggdrasil-telephony/src/settings.rs` (`language`), test in `crates/yggdrasil-asterisk-supervisor/tests/` e `crates/yggdrasil-telephony/tests/`

**Interfaces:**
- Produces: tarball di Asterisk con core sounds `it` ed `en` (`wav`, `g722`) e musica d'attesa standard; moduli aggiunti a `REQUIRED_MODULES` (almeno `app_playback`, `app_record`, `res_musiconhold`, `format_wav`, `format_sln`, `codec_g722`, `func_db`, `app_queue` già presente, `res_ari_recordings`, `res_ari_playbacks`, più quelli che servono a IVR/`Read`/`SayNumber` nei task 5-6, verificati con `check-closure.sh`); `TenantSettings.language: SystemLanguage::{It, En}` (default `It`); `sounds_base_dir(data_dir) -> PathBuf` persistente fuori dalla cartella della versione.

- [x] **Step 1: Test (falliscono):** `TenantSettings` senza `language` letto come `It`; valore sconosciuto rifiutato; `asterisk_config` scrive `musiconhold.conf` con la classe `default` sui file di sistema e include il file per-tenant generato dal Task 6; `manager.conf` resta `enabled = no` (test esistente invariato); `sounds_base_dir` non sta sotto `versions/`.
- [x] **Step 2:** FAIL.
- [x] **Step 3: Implementa:** scarica le release ufficiali dei core sounds (`it`, `en`) e della musica d'attesa da `downloads.asterisk.org` con checksum fissati in `versions.env`, verifica la licenza nei file scaricati e riportala in `asterisk-build/README.md`; aggiungi i moduli.
- [x] **Step 4:** build di Asterisk (`asterisk-build/build.sh`) e smoke test (`asterisk-build/smoke-test.sh`) con un `Playback(it/…)` di un suono di sistema → PASS; `cargo test -p yggdrasil-asterisk-supervisor -p yggdrasil-telephony` + clippy → PASS.
- [x] **Step 5: Commit** `feat: suoni di sistema in italiano e inglese e musica d'attesa nella build di Asterisk`.

### Task 3: Dominio — destinazioni, IVR, ring group, grafo dei riferimenti

**Files:**
- Create: `crates/yggdrasil-telephony/src/ivr.rs`, `crates/yggdrasil-telephony/src/ring_group.rs`, `crates/yggdrasil-telephony/src/references.rs`, test in `crates/yggdrasil-telephony/tests/`
- Modify: `crates/yggdrasil-telephony/src/route.rs` (`DestinationKind`, `Destination`, `InboundRoute.external_class`), `crates/yggdrasil-telephony/src/trunk.rs` (`accepts_foreign_cli`), `crates/yggdrasil-telephony/src/migrations.rs`, `crates/yggdrasil-telephony/src/sound.rs` (`sounds_using`), `crates/yggdrasil-telephony/src/class_of_service.rs` (uso come `external_class`), `crates/yggdrasil-telephony/src/lib.rs`

**Interfaces:**
- Consumes: Task 1 (`Sound`).
- Produces: `DestinationKind::{Extension, Queue, Ivr, RingGroup, Sound, Hangup, External}`; `Destination {kind, number, priority: Option<u8>}` (`priority` 0-10 solo per `Queue`, `number` vuoto per `Hangup`); `Ivr {name, number: Option<String>, greeting: String, options: BTreeMap<String, Destination>, timeout_s: u8, timeout_repeats: u8, no_input: Destination, invalid_sound: Option<String>, invalid_attempts: u8, invalid: Destination, direct_dial: bool, external_class: Option<String>, created_at}` in `ivrs` (default `timeout_s` 5 in 1-30, `timeout_repeats` 2, `invalid_attempts` 3); `RingGroup {name, number: Option<String>, strategy: RingStrategy::{All, Ordered, Memory}, members: Vec<RingMember::{Extension(String), External(String)}>, ring_s: u8, no_answer: Destination, cid_prefix: Option<String>, confirm_external: bool, external_class: Option<String>, created_at}` in `ring_groups` (`ring_s` default 20); CRUD per entrambi; `Trunk.accepts_foreign_cli: bool` (default `false`); `InboundRoute.external_class: Option<String>`; `references::uses(db, target: Ref) -> Vec<Ref>` e `references::would_cycle(db, from: Ref, to: &[Destination]) -> Option<Vec<Ref>>` con `Ref::{Sound, Ivr, RingGroup, Queue, Extension, Class, Schedule}`; errori `InUse(Vec<String>)`, `Cycle(Vec<String>)`, `ExternalClassRequired`; `number_taken(db, number)` esteso a IVR e ring group; migrazione nuova (trunk `accepts_foreign_cli: false`, indici).

- [ ] **Step 1: Test (falliscono):** documenti di rotte del pezzo 2 con `Destination {kind: extension|queue, number}` letti invariati (`priority: None`); valori nuovi serializzati in snake_case (`ring_group`, `ivr`, `sound`, `hangup`, `external`); `priority` fuori 0-10 o su un tipo diverso da `queue` rifiutata; IVR: opzioni solo `0`-`9`, `*`, `#`, audio d'apertura inesistente rifiutato, limiti di timeout e tentativi; ring group: membri interni inesistenti rifiutati, numero esterno validato come il cellulare; destinazione o membro `external` senza `external_class` → `ExternalClassRequired`, classe inesistente rifiutata; giro IVR A → ring group B → IVR A rifiutato con `Cycle(["ivr A", "ring_group B", "ivr A"])`; numero interno di un IVR uguale a un interno, a una coda o a un ring group rifiutato (e viceversa alla creazione dell'interno); cancellare audio, IVR, ring group, classe usati → `InUse` con l'elenco (Review Focus 4); migrazione: trunk esistente con `accepts_foreign_cli: false`, idempotente.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa** seguendo `queue.rs` e `schedule.rs` (errori `TelephonyError`, controlli di esistenza e di giro prima della scrittura); i chiamanti esistenti di `Destination` compilano con `priority: None`.
- [ ] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [ ] **Step 5: Commit** `feat: destinazioni componibili, IVR e ring group nel dominio`.

### Task 4: Dominio — code complete, follow-me e migrazione del cellulare

**Files:**
- Create: `crates/yggdrasil-telephony/src/follow_me.rs`, test in `crates/yggdrasil-telephony/tests/`
- Modify: `crates/yggdrasil-telephony/src/queue.rs`, `crates/yggdrasil-telephony/src/extension.rs` (`follow_me`, `can_record_sounds`), `crates/yggdrasil-telephony/src/migrations.rs`, `crates/yggdrasil-telephony/src/references.rs` (code e follow-me nel grafo)

**Interfaces:**
- Consumes: Task 3 (`Destination`, `references`).
- Produces: `QueueStrategy` più `RrMemory`, `Linear`, `FewestCalls`, `WRandom` (Asterisk `rrmemory`, `linear`, `fewestcalls`, `wrandom`); `Queue` più `moh: MusicOnHold::{System, Sounds{names: Vec<String>, random: bool}}`, `join_sound: Option<String>`, `announce_every_s: u16` (default 60, 0 spento), `announce_position: bool`, `announce_holdtime: bool`, `periodic_sound: Option<String>`, `max_wait_s: Option<u32>`, `on_timeout: Option<Destination>`, `max_len: Option<u16>`, `on_full: Option<Destination>`, `on_no_agents: Option<Destination>`, `agent_ring_s: u8` (15), `retry_s: u8` (5), `wrapup_s: u16` (0), `dynamic_agents: Vec<String>` (interni autorizzati), `members` invariato (fissi); `FollowMe {initial_ring_s: u8, steps: Vec<FollowMeStep{destination: Destination, ring_s: u8}>, confirm_external: bool, active_copy: bool}` (default `initial_ring_s` 15, `confirm_external` true; passi solo `extension`, `external`, `ring_group`, `queue`; `queue`/`ring_group` solo come ultimo passo); `Extension.follow_me: Option<FollowMe>`, `Extension.can_record_sounds: bool`; `QueueAgentCopy {queue, extension, paused: bool}` in collezione `queue_agents` (copia di AstDB); migrazione `mobile After` → follow-me.

- [ ] **Step 1: Test (falliscono):** documenti di coda del pezzo 1 letti con i default nuovi e comportamento invariato (strategia, membri fissi); strategie nuove serializzate in snake_case e tradotte nei nomi Asterisk; uscite verso destinazioni inesistenti rifiutate; audio della musica o degli annunci inesistente rifiutato; `dynamic_agents` con interno inesistente rifiutato; follow-me: passo `queue` non ultimo rifiutato, tipo `ivr` rifiutato, giro coda → follow-me → coda rifiutato; migrazione: interno con `mobile {number: "3331234567", mode: After{seconds: 20}}` → `mobile: None`, `follow_me {initial_ring_s: 20, steps: [{external 3331234567, ring_s: 30}], confirm_external: false, active_copy: true}`; `Together` invariato; idempotente; il cellulare non accetta più `After` in scrittura.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa** (ring del passo migrato: 30 s **(scelta del piano, il pezzo 1 non aveva un limite)**).
- [ ] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [ ] **Step 5: Commit** `feat: code complete e follow-me nel dominio, cellulare «dopo» migrato`.

### Task 5: Generazione — destinazioni, IVR, ring group e uscite esterne

**Files:**
- Create: `crates/yggdrasil-telephony/src/config_gen/apps.rs` (o modulo equivalente: `config_gen.rs` supera già 3000 righe, il nuovo codice va in un modulo suo)
- Modify: `crates/yggdrasil-telephony/src/config_gen.rs`, `crates/yggdrasil-telephony/tests/config_gen.rs` (o un file di test nuovo), l'interprete del dialplan dei test

**Interfaces:**
- Consumes: Task 3.
- Produces: un `Goto` di destinazione unico (`destination_goto(slug, &Destination) -> String`) usato da rotte, regole orarie, IVR, ring group, code, follow-me; context `tenant-{slug}-ivr_{nome}`, `tenant-{slug}-rg_{nome}`, `tenant-{slug}-ext_out` (uscita esterna con classe) nominati con le regole anti-collisione; contatore dei salti `YGG_HOPS` (limite 20, poi passaggio e `Hangup`); marcatori `YggStep` per `ivr`, `ring_group`, `sound`, `hangup`, `external`, `hop_limit` letti dal Task 8.

- [ ] **Step 1: Test (falliscono)** con l'interprete del dialplan: rotta in entrata → IVR, opzione `2` → coda; nessuna cifra per `timeout_repeats + 1` volte → `no_input`; tre cifre non valide → `invalid` con l'audio di sistema `option-is-invalid` se `invalid_sound` è vuoto; composizione diretta `101` con opzione `1` presente → interno 101 dopo l'attesa di 2 s fra le cifre, `1` seguito dal timeout → opzione 1 (Review Focus 3); ring group `ordered` 100, 101: 100 non risponde per `ring_s` → 101; `memory` riparte dal successivo dell'ultimo che ha risposto (chiave AstDB per ring group); `all` fa squillare tutti per `ring_s`; membro esterno esce con la classe del ring group, con `confirm_external` la conferma «premi 1»; `external` con classe che non permette il numero (internazionale) → chiusura con il passaggio, nessun `Dial` su trunk (Review Focus 5); identità: trunk con `accepts_foreign_cli` → numero del chiamante originale, senza → `caller_id` della rotta; `sound` → `Playback` del file del tenant poi `Hangup`; giro rimasto a mano nel database → salto con `warn` e limite di 20 salti nel dialplan; riferimento sparito → destinazione di riserva con `warn` (Review Focus 4); lingua del tenant impostata sul canale (`CHANNEL(language)`).
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa;** verifica i punti incerti (attesa fra le cifre con `WaitExten`/`Read`, conferma sui numeri esterni, `Playback` con percorso assoluto) su un Asterisk 22 vero in container (come nei pezzi precedenti) e registra le prove nel report.
- [ ] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [ ] **Step 5: Commit** `feat: IVR, ring group, destinazioni e uscite esterne nel dialplan`.

### Task 6: Generazione — code, operatori, follow-me, musica d'attesa e registrazione

**Files:**
- Modify: il modulo del Task 5, `crates/yggdrasil-telephony/src/config_gen.rs` (`queues.conf`, `musiconhold.conf` per tenant, codici), test del dialplan

**Interfaces:**
- Consumes: Task 2, 4, 5.
- Produces: `queues.conf` con le opzioni nuove e `persistentmembers = yes`; membri (fissi e dinamici) come canale che fa squillare tutti i telefoni dell'interno con `state_interface`; codici `*45`+coda, `*45`, `*46`, `*21`, `*77`+codice nel context interno; context di controllo `ygg-queue` (entra, esce, pausa, ripresa, lettura) e `ygg-followme` (attiva, disattiva) creati via ARI come `ygg-astdb`; follow-me nel context dell'interno con chiave AstDB `ygg/{slug}/followme/{interno}`; `*77` verso l'applicazione ARI `yggdrasil-record` con tenant e codice; classi `musiconhold.conf` `{slug}-{coda}` sui file del tenant.

- [ ] **Step 1: Test (falliscono)** con l'interprete e su `queues.conf`: coda con strategia `rrmemory`, `timeout` per operatore 15, `retry` 5, `wrapuptime` 0, annunci di posizione ogni 60 s, `joinempty`/`leavewhenempty` tali che nessun operatore → `on_no_agents` subito; `max_wait_s` → `on_timeout`; `max_len` → `on_full`; priorità della destinazione impostata (`QUEUE_PRIO`); `*45600` da interno autorizzato → `AddQueueMember`, di nuovo → `RemoveQueueMember`; da interno non autorizzato → messaggio e nessun cambio; `*45` → tutte le code autorizzate; `*46` → pausa su tutte, di nuovo ripresa; follow-me attivo: interno squilla 15 s, poi passo esterno con l'interno che continua a squillare, conferma «1» sul passo esterno; passo `queue` finale ferma lo squillo dell'interno; `*21` inverte la chiave AstDB; follow-me non scatta per una chiamata da coda o ring group; `*77` + codice esistente da interno con `can_record_sounds` → `Stasis(yggdrasil-record,…)`, da interno senza flag → rifiuto; musica d'attesa della coda sulla classe del tenant; rigenerazione con membri dinamici presenti non li elenca come fissi (Review Focus 2).
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa;** prova su Asterisk 22 vero: `persistentmembers` dopo riavvio e dopo `module reload app_queue`, squillo di tutti i telefoni dell'operatore con stato occupato rispettato, lettura `QUEUE_MEMBER`/`QUEUE_WAITING_COUNT` via ARI; prove nel report.
- [ ] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [ ] **Step 5: Commit** `feat: code con operatori dinamici, follow-me, musica d'attesa e registrazione dal telefono nel dialplan`.

### Task 7: Servizi, REST e ARI

**Files:**
- Create: `crates/yggdrasil-server/src/services/{sounds,ivrs,ring_groups,queue_agents,follow_me}.rs`, `crates/yggdrasil-server/src/sound_recorder.rs` (applicazione ARI `yggdrasil-record`), test in `crates/yggdrasil-server/tests/`
- Modify: `crates/yggdrasil-server/src/services/{queues,extensions,routes,trunks,mod}.rs`, `crates/yggdrasil-server/src/api/…` (router REST), `crates/yggdrasil-acl/src/{module,seed}.rs` (moduli `Sounds`, `Ivr`, `RingGroups`), `crates/yggdrasil-ari/src/` (registrazione, riproduzione, lettura di funzioni, canale di controllo), `crates/yggdrasil-server/src/main.rs` (avvio dell'applicazione ARI, semina e copia periodica di AstDB)

**Interfaces:**
- Consumes: Task 1-6.
- Produces: servizi `sounds::{list, get, upload(tenant, name, bytes), create_pending, update, delete, file(tenant, name)}`, `ivrs::*`, `ring_groups::*` (CRUD), `queues::{update (campi nuovi), live(tenant, number) -> QueueLive{agents: Vec<AgentLive{extension, logged_in, paused, in_call, static_member}>, waiting: u32}, agent_login, agent_logout, agent_pause, agent_resume}`, `follow_me::{get, set, set_active, active}`, `trunks::set_foreign_cli`, `settings::set_language`; REST sotto `/{tenant}/…` (`sounds` con multipart e `GET …/sounds/{name}/file`, `ivrs`, `ring-groups`, `queues/{n}/live`, `queues/{n}/agents/{ext}/{login|logout|pause|resume}`, `extensions/{n}/follow-me`, `extensions/{n}/follow-me/active`) con i permessi dei Global Constraints (percorsi nel report); ogni modifica rigenera come oggi; all'avvio e dopo ogni generazione semina AstDB dalla copia dove la chiave manca; copia periodica AstDB → MongoDB (follow-me attivo, operatori) **(periodo scelto dal task, ≤ 60 s)**.

- [ ] **Step 1: Test (falliscono):** permessi per ogni endpoint (Elenco legge, Scrittura scrive, estraneo 403, altro tenant 404); upload multipart di WAV e MP3 → file convertiti nella cartella del tenant e durata salvata; upload non valido → 422 sul campo, file precedente intatto (Review Focus 1); oltre 20 MB → 413 senza leggere tutto in memoria; `GET …/file` serve il WAV convertito con `Content-Type: audio/wav`, mai un file di un altro tenant; cancellazioni in uso → 409 con l'elenco; operatori: login/logout/pausa via ARI con il canale di controllo (ARI finto nei test unitari, Asterisk vero nel test di integrazione esistente se c'è); `live` legge lo stato; semina: AstDB senza chiave + copia «attivo» → chiave scritta; AstDB con chiave → copia aggiornata da AstDB, mai il contrario (Review Focus 2); `yggdrasil-record`: canale in Stasis con tenant e codice → registrazione ARI, conversione, salvataggio, `origin: Recorded`, riascolto e conferma 1/2; codice inesistente → messaggio e riaggancio.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa** seguendo `services/schedules.rs` e `services/queues.rs` del pezzo 2 (errori, `regenerate`, `tenant_call`).
- [ ] **Step 4:** `cargo test --workspace` + clippy → PASS.
- [ ] **Step 5: Commit** `feat: API di audio, IVR, ring group, operatori delle code e follow-me`.

### Task 8: Registro chiamate

**Files:**
- Modify: `crates/yggdrasil-server/src/cdr/collector.rs` (+ test e fixture), tipi in `crates/yggdrasil-telephony/src/cdr/`, `crates/yggdrasil-ui/src/server/cdr.rs` (`step_sentence`/`step_columns`), `crates/yggdrasil-ui/src/pages/cdr_path.rs` (`entry()`)

**Interfaces:**
- Consumes: marcatori dei Task 5 e 6.
- Produces: passaggi nuovi con le frasi della spec §7 («IVR Benvenuto: premuto 2 → coda Vendite», «IVR Benvenuto: nessuna scelta → …», «IVR Benvenuto: opzione non valida → …», «Ring group Commerciale: risposto da interno 101», «… nessuna risposta → …», «Coda Vendite: attesa 45 s → risposto da interno 102», «… tempo massimo → …», «… nessun operatore → …», «Follow-me di 100: passo 2 (cellulare) → risposto», «Audio Chiusura e riaggancio», uscita esterna rifiutata, limite di salti); coda con nome e numero; un solo record per chiamata.

- [ ] **Step 1: Test (falliscono)** con fixture vere registrate su Asterisk 22 (come nei pezzi precedenti) per IVR con scelta, ring group con secondo membro, coda con attesa e risposta, follow-me con passo esterno; frasi e colonne; la linea del tempo web mostra i passaggi nuovi con icona e frase da `step_sentence` (non il ramo generico); passaggi esistenti invariati.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa.**
- [ ] **Step 4:** build-site + `cargo test --workspace` + clippy → PASS.
- [ ] **Step 5: Commit** `feat: IVR, ring group, code e follow-me nel registro chiamate`.

### Task 9: Pannello web

**Files:**
- Create: pagine in `crates/yggdrasil-ui/src/pages/` (audio, IVR, ring group, editor della destinazione, follow-me, vista dal vivo della coda), server function in `crates/yggdrasil-ui/src/server/` e `crates/yggdrasil-server/src/ui_*.rs`, testi e validazioni condivisi in `crates/yggdrasil-ui/src/call_apps.rs`, test UI e server
- Modify: pagine di code, interni, trunk, rotte in entrata (destinazione e `external_class`), impostazioni (lingua); navigazione; `crates/yggdrasil-ui/rust-ui.lock` (`attachment`, `progress` e quello che serve via `packaging/ui/rust-ui-add.sh`); `packaging/dev/ui-screenshots.mjs`

**Interfaces:**
- Consumes: Task 7 (servizi), Task 3-4 (tipi).
- Produces: voci «Audio», «IVR», «Ring group» nel gruppo Telefonia (con i loro moduli: Elenco); editor della destinazione unico (tipo + elemento, priorità per la coda, avviso se manca `external_class`) riusato in rotte, regole orarie, IVR, ring group, code, follow-me; caricamento con `input` `type="file"` e avanzamento; «Ascolta» con `Button` che riproduce senza controlli nativi; codice telefono e istruzioni `*77`; vista dal vivo della coda (aggiornamento come le chiamate attive) con entra/esci/pausa; follow-me nella pagina dell'interno con attivo/non attivo; `accepts_foreign_cli` nella pagina del trunk; lingua nelle impostazioni; il cellulare offre solo «insieme».

- [ ] **Step 1: Test (falliscono):** SSR con `data-name` dei componenti; guardia `no_raw_controls` verde (nessun `<audio controls>`, nessun `<input type=file>` fuori dal componente del registro); voci di menu solo con il permesso; `assert_edit_page` per audio, IVR, ring group, coda, interno; editor della destinazione con tutti i tipi e i campi documentati; avviso IVR «l'opzione 1 è l'inizio dell'interno 101»; elemento in uso: eliminazione bloccata con l'elenco; server function con permessi.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa** con il kit.
- [ ] **Step 4:** build-site + `cargo test --workspace` + clippy → PASS; screenshot (chiaro/scuro, 1440/390) di audio, IVR, ring group, coda con vista dal vivo, follow-me, guardati e corretti; prova nella demo: caricare un MP3, ascoltarlo, creare un IVR che lo usa, collegarlo a una rotta, ring group, coda con un operatore che entra dal pannello, follow-me, con i toast.
- [ ] **Step 5: Commit** `feat: audio, IVR, ring group, code e follow-me nel pannello web`.

### Task 10: TUI

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/{sounds,ivrs,ring_groups}.rs`
- Modify: `crates/yggdrasil-tui/src/protocol.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`, moduli TUI di code, interni, trunk, rotte e impostazioni, test di render

**Interfaces:**
- Consumes: Task 9 (server function, testi e validazioni in `crates/yggdrasil-ui/src/call_apps.rs`).
- Produces: `Op` nuove con lo stesso nome e permesso delle server function; sezioni «Audio» (caricamento da percorso sul server, niente ascolto), «IVR», «Ring group»; destinazione con lo stesso editor logico della web; coda con vista dal vivo e azioni sugli operatori; follow-me nell'interno.

- [ ] **Step 1: Test (falliscono):** render 80×24 delle viste nuove, voci di menu solo con il permesso, caricamento da percorso (file inesistente o non audio → errore sul campo), azioni sugli operatori che inviano l'`Op` giusta, richieste del protocollo con i nomi giusti, permessi e isolamento nel test del canale.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3: Implementa** seguendo `ui/schedules.rs` e `ui/queues.rs`; testi e regole condivisi con la web.
- [ ] **Step 4:** `cargo test --workspace` + clippy → PASS; prova nella demo con frame testuali.
- [ ] **Step 5: Commit** `feat: audio, IVR, ring group, code e follow-me nella TUI`.

### Task 11: Prova end-to-end, demo e documenti

**Files:**
- Modify: `packaging/test/in-container-test.sh`, `packaging/test/sipp/` (scenari nuovi, DTMF RFC 2833), `packaging/dev/demo-provision.sh` (seed: audio di benvenuto, IVR, ring group, coda con operatori dinamici, follow-me), `packaging/README.md`, `docs/progress/{STATE,JOURNAL}.md`, `docs/roadmap.md`, spec (sezione «Scostamenti decisi in esecuzione»)

- [ ] **Step 1: Scenari SIPp** (sezione nuova del test di installazione): audio WAV e MP3 caricati dalla REST e riprodotti nell'IVR (verifica nel log di Asterisk e nel registro); IVR: opzione DTMF → coda, nessuna scelta → destinazione, composizione diretta; ring group `ordered` (il primo non risponde, risponde il secondo); coda: operatore entra con `*45`, chiamata gli arriva, in pausa con `*46` → «nessun operatore», tempo massimo → destinazione; follow-me: l'interno non risponde, risponde il passo esterno su un trunk SIPp con la conferma «1»; uscita esterna verso un numero non permesso dalla classe → chiusa (Review Focus 5); suoni di sistema italiani presenti; riavvio di Asterisk con operatori entrati → stato conservato (Review Focus 2); registro chiamate verificato su ognuno.
- [ ] **Step 2:** test di installazione explicit su debian-12 e alpine-3.22 → PASS.
- [ ] **Step 3:** demo aggiornata (`run-demo.sh seed`), screenshot finali guardati.
- [ ] **Step 4:** documenti (STATE: pezzo chiuso in attesa di merge; JOURNAL: decisioni e minori rinviati alla Fase 11; roadmap: Fase 2 pezzo 3; README: audio e formati, suoni di sistema e licenza, IVR, ring group, code e codici `*45`/`*46`, follow-me e `*21`, `*77`, classe per le uscite esterne, «accetta numeri non miei»).
- [ ] **Step 5: Commit** `test: prova end-to-end delle applicazioni di chiamata` e `docs: Fase 2, pezzo 3 (applicazioni di chiamata)`.
