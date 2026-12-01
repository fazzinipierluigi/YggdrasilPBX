# Registrazioni ed esportazione del registro chiamate (Fase 2, pezzo 6) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** registrare le chiamate per regola e a richiesta con `*1`, registrare le sale di conferenza, e permettere di consultarle con permessi e audit. In più, esportare in CSV il registro chiamate. Tutto con REST, web e TUI, e con la prova SIPp su Asterisk reale.

**Architecture:**
- Le regole diventano `MixMonitor` nel dialplan generato. Il tasto `*1` è `automixmon` di `features.conf`, acceso con le opzioni `X`/`x` di `Dial` e `Queue` solo per gli interni autorizzati.
- I file nascono sotto la cartella dati di Asterisk. Il dialplan emette il passo `recording` con i marker `YggStep`, e il collettore del registro scrive i metadati nella collezione `recordings`.
- Le sale si registrano con la registrazione dei bridge di ARI, nell'applicazione `yggdrasil-services`.
- Un lavoro periodico di `yggdrasil` cancella file e metadati scaduti.
- L'esportazione CSV legge il registro in streaming, con gli stessi filtri e lo stesso mascheramento della ricerca.

**Tech Stack:** Rust, Axum, Leptos/rust-ui, ratatui, MongoDB, Asterisk 22.11 (`app_mixmonitor`, `features.conf`, ARI `bridges/{id}/record`), SIPp.

**Spec:** `docs/superpowers/specs/2026-11-30-phase2-recordings-design.md`

## Global Constraints

- **Git**
  - Branch `feat/phase2-recordings`.
  - Commit senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp`; grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings` puliti.
- **Test**
  - Mai `cargo test` in background, mai due suite insieme, mai due comandi cargo nello stesso comando.
  - Ogni test con MongoDB sotto `flock target/tmp/testcontainers.lock`; ogni comando cargo con `TMPDIR=$PWD/target/tmp`.
  - Zero container testcontainers rimasti a fine task. Negli agenti in parallelo nessun test con testcontainers.
- **Asterisk:** resta figlio di `yggdrasil`; supervisione, unit systemd e OpenRC non cambiano. Il tarball di Asterisk non cambia e il pacchetto non contiene suoni nuovi.
- **Log:** nessun log riporta numeri di telefono, nomi esterni o percorsi di file che li contengano. I nomi dei file non contengono numeri.
- **Valori**

  | Voce | Valore |
  |---|---|
  | conservazione delle registrazioni | 30 giorni, da 1 a 3650, contata dalla fine del tratto |
  | formato | WAV mono, 8 kHz, 16 bit |
  | percorso | `recordings/<tenant>/<AAAA>/<MM>/<GG>/<nome>.wav` sotto la cartella dati di Asterisk, date in UTC |
  | tasto | `*1` (avvia e ferma) |
  | opzioni di `MixMonitor` per regola | `b` (solo con le parti collegate) |
  | registrazione dell'interno | `none`, `inbound`, `outbound`, `all`; predefinita `none` |
  | avviso | acceso di base; senza audio scelto, un bip |
  | avviso in conferenza | `conf-now-recording`, oppure un audio della libreria scelto nella sala |
  | righe massime del CSV | 100.000 |
  | CSV | UTF-8 con BOM, separatore `;`, virgolette RFC 4180, data `AAAA-MM-GG hh:mm:ss` nel fuso del tenant |
  | caratteri iniziali neutralizzati nel CSV | `=`, `+`, `-`, `@`, tabulazione, ritorno a capo: apostrofo davanti |
  | nome del CSV | `registro-chiamate-<tenant>-<da>-<a>.csv` |
- **Permessi**

  | Azione | Permesso |
  |---|---|
  | elenco, ascolto, download delle registrazioni | `CallRecordings: Lettura`; ascolto e download con una voce di audit senza numeri |
  | cancellazione e conservazione | `CallRecordings: Scrittura` |
  | opzioni di registrazione su rotte, code, interni, sale | il permesso di modifica di quell'oggetto |
  | esportazione CSV | `Cdr: Lettura`, con una voce di audit (utente, filtri, righe) |
  | numeri e nomi esterni in elenco e CSV | le regole di `PersonalData` del registro chiamate |
  | un altro tenant | 404 |
- **UI:** solo componenti rust-ui, tutta larghezza; screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Piano:** spuntare ogni casella appena il passo è fatto, sul piano nel checkout principale.

## Review Focus

1. **Doppia registrazione:** una chiamata entra da una rotta registrata, va in una coda registrata e risponde un interno con regola `all`. Atteso: un solo file e un solo passo `recording`, con l'origine della rotta (test nel Task 3).
2. **Tasto contro regola:** `*1` acceso, poi la chiamata viene trasferita in una coda registrata. Atteso: il tratto a richiesta si chiude, parte quello della regola, un nuovo `*1` dà il bip d'errore (Task 1 e sezione 16l).
3. **Conservazione ridotta:** da 90 a 7 giorni con 50 registrazioni oltre i 7 giorni. Atteso: l'anteprima dice 50, dopo il salvataggio il giro successivo cancella file e metadati, nessun file orfano (test nel Task 4).
4. **CSV ostile:** un nome esterno `=HYPERLINK("http://x")` e un numero `+39…`. Atteso: entrambi con l'apostrofo, il numero mascherato senza `PersonalData` (test nel Task 6).
5. **File sparito:** qualcuno cancella a mano un file. Atteso: l'elenco mostra «file mancante», l'ascolto risponde 404 con un messaggio chiaro, nessun errore 500 (test nel Task 7).

---

### Task 1: Prova su Asterisk reale (cancello del piano)

**Files:**
- Create:
  - `packaging/test/sipp/spike-recordings/`, sul modello di `spike-voicemail/`: `run.sh`, `inside.sh`, `Dockerfile` e configurazione minima;
  - `docs/progress/tasks/2026-11-30-prova-registrazioni.md`.
- Modify: la spec, sezione nuova «Scostamenti decisi in esecuzione», solo se la prova cambia il design.

- [x] **Step 1: Regola.** `MixMonitor(<file>.wav,b)` dopo `Set(__YGG_REC=1)`: una chiamata collegata produce un file WAV mono 8 kHz con l'audio di entrambe le parti, senza la musica d'attesa. Una seconda regola che trova `YGG_REC` non avvia un secondo file.
- [x] **Step 2: Tasto.** `features.conf` con `automixmon => *1`, `Dial(...,X)` e `x`, `Queue(...,X)`. Da SIPp, `*1` avvia e un secondo `*1` ferma. Registrare: nome e cartella del file con `TOUCH_MIXMONITOR`, `TOUCH_MIXMONITOR_PREFIX`, `TOUCH_MIXMONITOR_FORMAT`; i bip all'inizio e alla fine (`TOUCH_MIXMONITOR_BEEP` o `MixMonitor` con `B`/`p`).
- [x] **Step 3: Tasto e regola.** Con un tratto a richiesta attivo, la regola lo chiude (`StopMixMonitor`) e avvia il suo. Con `YGG_REC=1`, `*1` non avvia nulla: trovare come dare il bip d'errore (per esempio un `automixmon` sostituito da una funzione `applicationmap` che controlla la variabile).
- [x] **Step 4: Scoperta dei file.** Un hangup handler (`hangup_handler_push`) emette `UserEvent(YggStep,kind: recording,…)` per ogni tratto, con file, inizio e fine. Provare anche il tratto a richiesta chiuso a metà chiamata.
- [x] **Step 5: Avviso.** `Dial` con `A(<audio>)` verso il chiamato; avviso prima del collegamento su rotta in entrata e in coda; bip quando non c'è audio.
- [x] **Step 6: Trasferimenti.** Trasferimento cieco e assistito con la regola attiva: su quale canale resta la registrazione, quanti tratti, che `linkedid`.
- [x] **Step 7: Conferenza.** `POST /bridges/{id}/record` su un bridge mixing in Stasis: file, formato, `RecordingFinished` all'uscita dell'ultimo; ripresa in un file nuovo dopo una riconnessione ARI.
- [x] **Step 8: Permessi.** Asterisk non root scrive in `recordings/<tenant>/…`; `yggdrasil` legge e cancella.
- [x] **Step 9: Scrivere gli esiti nel documento.** Per ogni caso che fallisce, scegliere la riserva più vicina alla spec e annotarla. Fermarsi solo se manca anche la riserva.
- [x] **Step 10: Commit** `test: prova delle registrazioni su Asterisk reale`

### Task 2: Dominio — opzioni, impostazioni, metadati

**Files:**
- Create: `crates/yggdrasil-telephony/src/recording.rs`
- Modify:
  - `lib.rs`;
  - `migrations.rs` (versione 12): collezione `recordings` con indici su `ended_at`, `linkedid` e `(started_at desc)`;
  - `settings.rs`: `recording_retention_days: u16` (30), `recording_announce_sound: Option<String>`;
  - `route.rs`: `record: RecordOption` sulle rotte in entrata e in uscita;
  - `queue.rs`: `record: RecordOption`;
  - `extension.rs`: `record_mode: ExtensionRecordMode`, `record_on_demand: bool`;
  - `conference.rs`: `record: bool`, `record_announce_sound: Option<String>`;
  - `cdr/record.rs`: passo `recording`.
- Test: `crates/yggdrasil-telephony/tests/recording.rs`

**Interfaces:**
- Produces:
  - `pub struct RecordOption { enabled: bool, announce: bool, announce_sound: Option<String> }`, predefinito spento con `announce: true`;
  - `pub enum ExtensionRecordMode { None, Inbound, Outbound, All }`, predefinito `None`;
  - `pub enum RecordingOrigin { InboundRoute{id,name}, OutboundRoute{id,name}, Queue{id,name}, Extension{number}, OnDemand{extension}, Conference{id,name} }`;
  - `pub struct RecordingMeta { id, linkedid, origin: RecordingOrigin, file: String, started_at, ended_at, duration_s: u32, size_bytes: u64, caller, called, missing: bool }`;
  - `insert_recording(db, &RecordingMeta) -> Result<bool, _>`, idempotente su `file`;
  - `list_recordings(db, &RecordingQuery, page) -> Vec<RecordingMeta>` con filtri data, numero, interno, origine;
  - `get_recording(db, id)`, `delete_recording(db, id)`, `mark_missing(db, id)`;
  - `expired_recordings(db, now, retention_days) -> Vec<RecordingMeta>`, `count_expired(db, now, retention_days) -> u64`;
  - `retention_days_valid(u16) -> bool` (1..=3650);
  - `recording_dir(slug, ended_at) -> PathBuf` con `AAAA/MM/GG` in UTC.
- Campi nuovi con `serde(default)`: i documenti esistenti si leggono senza migrare.

- [x] **Step 1: Scrivere i test falliti:**
  - `record_options_default_off_with_announce`
  - `old_documents_read_with_defaults`
  - `retention_range_is_1_to_3650`
  - `recording_dir_uses_utc_dates`
  - `insert_is_idempotent_on_file`
  - `expired_counts_from_end_of_segment`
  - `list_filters_by_date_number_extension_origin`
  - `cdr_step_recording_round_trips`
- [x] **Step 2: Eseguire `cargo test -p yggdrasil-telephony --test recording`: FAIL**
- [x] **Step 3: Implementare.** La migrazione 12 crea `recordings` e gli indici, con un `down` che li rimuove.
- [x] **Step 4: Eseguire i test: PASS.** Poi `cargo test -p yggdrasil-telephony`.
- [x] **Step 5: Commit** `feat: opzioni e metadati delle registrazioni`

### Task 3: Generazione — dialplan e `features.conf`

**Files:**
- Create: `crates/yggdrasil-telephony/src/config_gen_recording.rs`
- Modify:
  - `config_gen.rs`: interni (`record_mode`, `X`/`x` per `record_on_demand`), hangup handler;
  - `config_gen_apps.rs`: rotte in entrata e code;
  - `config_gen.rs` o il file delle uscite: rotte in uscita con `A(...)`;
  - generazione di `features.conf` nel supervisore;
  - creazione di `recordings/<tenant>` con i permessi provati nel Task 1.
- Test: `crates/yggdrasil-telephony/tests/config_gen_recording.rs`

**Interfaces:**
- Consumes: il Task 2.
- Produces: `render_features_conf() -> String`; la subroutine `ygg-rec-start(origin,announce)` nel dialplan di ogni tenant, che controlla `YGG_REC`, chiude un tratto a richiesta, suona l'avviso (audio o bip) e avvia `MixMonitor`; l'hangup handler che emette `YggStep` `recording`.

- [x] **Step 1: Scrivere i test falliti:**
  - `inbound_route_with_record_starts_mixmonitor`
  - `queue_with_record_starts_mixmonitor`
  - `outbound_route_announces_to_callee_with_dial_a`
  - `extension_modes_cover_inbound_outbound_all`
  - `second_rule_does_not_start_a_second_recording`
  - `announce_off_skips_the_audio`
  - `missing_announce_sound_plays_a_beep`
  - `on_demand_adds_x_only_for_authorised_extensions`
  - `features_conf_maps_star1_to_automixmon`
  - `hangup_handler_emits_recording_step`
  - `file_names_contain_no_numbers`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare** secondo gli esiti del Task 1.
- [x] **Step 4: Eseguire i test: PASS.** Poi i test di generazione esistenti del crate.
- [x] **Step 5: Commit** `feat: generazione delle registrazioni nel dialplan`

### Task 4: Collettore e conservazione

**Files:**
- Create: `crates/yggdrasil-server/src/recordings/mod.rs`, `purge.rs`
- Modify:
  - `crates/yggdrasil-server/src/cdr/collector.rs`: il passo `recording` scrive anche `RecordingMeta` (dimensione e durata lette dal file);
  - `lifecycle.rs`: avvio del lavoro di pulizia.
- Test: `crates/yggdrasil-server/tests/recordings_purge.rs`, con una cartella finta su `tempdir`

**Interfaces:**
- Consumes: il Task 2.
- Produces: `run_recording_purge(state)`, ogni ora (mia scelta del piano); `purge_tenant(db, root, now) -> PurgeReport { deleted, missing }`; `audio_file(root, &RecordingMeta) -> Option<PathBuf>` che rifiuta percorsi fuori da `recordings/<tenant>`.

- [x] **Step 1: Scrivere i test falliti:**
  - `collector_writes_metadata_for_each_segment`
  - `purge_deletes_file_and_metadata_after_retention`
  - `reduced_retention_deletes_on_next_run`
  - `missing_file_is_marked_not_an_error`
  - `audio_file_rejects_paths_outside_the_tenant`
  - `purge_never_touches_another_tenant`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: Eseguire i file di test toccati: PASS**
- [x] **Step 5: Commit** `feat: metadati e conservazione delle registrazioni`

### Task 5: Registrazione delle conferenze

**Files:**
- Modify:
  - `crates/yggdrasil-ari/src/bridges.rs`: `record_bridge(id, name, format)`, `stop_recording(name)` e `StasisEvent::RecordingFinished` se mancano;
  - `crates/yggdrasil-server/src/call_services/conference.rs`: avvio al primo ingresso, avviso a ogni ingresso, fine con la sala vuota;
  - `reconcile.rs`: ripresa in un file nuovo.
- Test: `crates/yggdrasil-ari/tests/`, e i test di conferenza del server.

- [x] **Step 1: Scrivere i test falliti:**
  - `record_bridge_hits_the_expected_path`
  - `recorded_room_starts_with_first_member`
  - `each_member_hears_the_announcement`
  - `empty_room_stops_and_writes_metadata`
  - `reconnect_keeps_the_live_recording`, `reconnect_reopens_when_the_recording_is_gone`, `finished_while_disconnected_is_collected_from_stored` (al posto di `reconnect_resumes_in_a_new_file`: vince lo scostamento 1 della spec)
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: `cargo test -p yggdrasil-ari`, poi i file di test della conferenza: PASS**
- [x] **Step 5: Commit** `feat: registrazione delle sale di conferenza`

### Task 6: Esportazione CSV del registro

Indipendente dai Task 3-5: può girare in parallelo, in un worktree, senza testcontainers fino al merge.

**Files:**
- Create: `crates/yggdrasil-telephony/src/cdr/export.rs`
- Modify:
  - `crates/yggdrasil-server/src/services/cdr.rs`: `export`;
  - il modulo REST del registro: `GET …/cdr/export`.
- Test: `crates/yggdrasil-telephony/tests/cdr_export.rs` (funzioni pure), `crates/yggdrasil-server/tests/cdr_export_api.rs`

**Interfaces:**
- Produces:
  - `csv_field(&str) -> String` (virgolette e neutralizzazione delle formule);
  - `csv_header() -> String` con BOM;
  - `csv_row(&CdrRecord, &Masking, tz) -> String`;
  - `path_summary(&CdrRecord) -> String` («IVR Principale → coda Vendite → interno 201»);
  - `services::cdr::export(ctx, query) -> Result<impl Stream<Item = Bytes>, ServiceError>`, con `count_documents` prima e `ServiceError::TooMany` sopra 100.000.

- [x] **Step 1: Scrivere i test falliti:**
  - `formula_prefixes_get_an_apostrophe`
  - `semicolons_and_quotes_are_escaped`
  - `header_starts_with_bom`
  - `dates_use_the_tenant_timezone`
  - `path_summary_joins_steps`
  - `export_masks_numbers_and_names_without_personal_data`
  - `export_over_limit_is_rejected_before_streaming`
  - `export_is_audited_with_filters_and_rows`
  - `export_needs_cdr_read`
  - `export_cross_tenant_is_404`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare** riusando `build_query` e la funzione di mascheramento del registro.
- [x] **Step 4: PASS**
- [x] **Step 5: Commit** `feat: esportazione CSV del registro chiamate`

### Task 7: Servizi e REST delle registrazioni

**Files:**
- Create: `crates/yggdrasil-server/src/services/recordings.rs`, il modulo REST sul modello di `parking.rs`
- Modify: `services/settings.rs` (conservazione con anteprima), i servizi di rotte, code, interni e sale per le opzioni.
- Test: `crates/yggdrasil-server/tests/recordings_api.rs`

**Interfaces:**
- Produces:
  - `list(ctx, query, page)`, `get(ctx, id)`, `audio(ctx, id, AudioUse)`, `delete(ctx, id)`;
  - `retention_preview(ctx, days) -> u64`, `set_retention(ctx, days)`;
  - REST `GET /recordings`, `GET /recordings/{id}`, `GET /recordings/{id}/audio`, `DELETE /recordings/{id}`, `GET/PUT …/settings/recordings` (con `preview` nella risposta del PUT a `dry_run`).

- [x] **Step 1: Scrivere i test falliti:**
  - `list_needs_call_recordings_read`
  - `list_masks_numbers_without_personal_data`
  - `listening_is_audited_without_numbers`
  - `delete_needs_write_and_keeps_the_cdr_step`
  - `missing_file_gives_404_not_500`
  - `retention_preview_counts_what_will_be_deleted`
  - `options_follow_the_object_permission`
  - `cross_tenant_is_404`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: PASS**
- [x] **Step 5: Commit** `feat: servizi e REST delle registrazioni`

### Task 8: Pannello web

Gira in parallelo con il Task 9, in worktree separati, senza testcontainers.

**Files:**
- Create: `crates/yggdrasil-ui/src/pages/recordings.rs`, `crates/yggdrasil-server/src/ui_recordings.rs`
- Modify: `pages/cdr.rs` (pulsante «Esporta», icona «registrata», ascolto nel dettaglio), `pages/settings.rs` (conservazione con conferma, audio dell'avviso), le pagine di rotte, code, interni e sale, il menu.

- [x] **Step 1: Scrivere i test falliti:**
  - `recordings_page_renders_for_privacy_admin`
  - `pages_forbidden_without_module`, esteso a `CallRecordings`
  - `player_only_with_call_recordings_read`
  - `export_button_links_the_current_filters`
  - `retention_change_asks_confirmation_with_count`
  - `missing_announce_sound_warning_shows`
  - `on_demand_option_shows_the_star1_note`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare con i soli componenti rust-ui.** Il lettore audio è quello del pezzo 3.
- [x] **Step 4: PASS**
- [x] **Step 5: Screenshot chiaro e scuro, a 1440 e a 390,** in `target/tmp/ui-shots-rec/`, e guardarli.
- [x] **Step 6: Commit** `feat: pagine delle registrazioni ed esportazione`

### Task 9: TUI

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/recordings.rs`
- Modify: `protocol.rs`, `ui/mod.rs`, `shell.rs`, `ui/cdr.rs` (comando REST dell'esportazione), le schede di rotte, code, interni e sale, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`

- [x] **Step 1: Scrivere i test falliti:**
  - `recordings_list_renders_masked`
  - `delete_recording_needs_write`
  - `cdr_page_shows_the_export_command`
  - `record_options_edit_in_forms`
  - `missing_announce_sound_warning_shows`
  - `dispatch_enforces_permissions`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare.** Nessuna riproduzione audio nella TUI.
- [x] **Step 4: `cargo test -p yggdrasil-tui`: PASS**
- [x] **Step 5: Commit** `feat: registrazioni nella TUI`

### Task 10: Prova end-to-end e documenti

**Files:**
- Create: gli scenari in `packaging/test/sipp/`.
- Modify: `packaging/test/in-container-test.sh` (sezione `16l`), `packaging/README.md`, `docs/roadmap.md`, `docs/progress/JOURNAL.md`, `docs/progress/STATE.md`.

- [x] **Step 1: Scrivere la sezione 16l** con tutti i casi del §10 della spec.
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0 e sezione 16l verde.
- [x] **Step 4: Lo stesso su `alpine-3.22`.**
- [x] **Step 5: Eseguire i test per crate, uno alla volta, più clippy e fmt.** Atteso: 0 falliti.
- [x] **Step 6: Aggiornare README, roadmap, JOURNAL e STATE** con esiti e limiti reali (anche la chiusura del pezzo 5, unito in `develop` il 2026-11-30).
- [x] **Step 7: Commit** `test: prova end-to-end delle registrazioni`
