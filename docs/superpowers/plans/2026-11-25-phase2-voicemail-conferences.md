# Voicemail e conferenze (Fase 2, pezzo 5) — Piano

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** dare a ogni tenant caselle vocali native con avviso email da `yggdrasil`, e sale di conferenza in Rust via ARI. Tutto con REST, web e TUI, e con la prova SIPp su Asterisk reale.

**Architecture:**
- La voicemail usa `app_voicemail`. `voicemail.conf` è generato, lo spool resta nel formato file, la MWI passa da `mailboxes=` e `pollmailboxes`.
- `yggdrasil` osserva lo spool e spedisce gli avvisi con `lettre`, da una coda persistente.
- Le conferenze girano nell'applicazione Stasis `yggdrasil-services` del pezzo 4, con bridge di mixaggio e sessioni in MongoDB riconciliate.

**Tech Stack:** Rust, Axum, Leptos/rust-ui, ratatui, MongoDB, Asterisk 22.11 (`app_voicemail`, ARI, Stasis), `lettre`, `notify`, SIPp.

**Spec:** `docs/superpowers/specs/2026-11-25-phase2-voicemail-conferences-design.md`

## Global Constraints

- **Git**
  - Branch `feat/phase2-voicemail-conf`.
  - Commit senza alcuna attribuzione AI: niente `Co-Authored-By`, niente `Claude-Session`.
  - Nessun push. A fine branch, merge fast-forward locale in `develop`.
- **Lingua:** testi, commenti, commit e documenti in italiano con accenti corretti.
- **Ricerche:** quelle strutturali con `codebase-memory-mcp`; grep solo per letterali e configurazione.
- **Qualità del codice**
  - Nessun `unwrap`/`expect`/`panic!` nuovo nei `src/` di produzione.
  - Ogni task chiude con `cargo fmt --all --check` e `cargo clippy --workspace --all-targets -- -D warnings` puliti.
- **Test**
  - Mai `cargo test` in background, mai due suite insieme.
  - `RUST_TEST_THREADS=4` da `.cargo/config.toml`.
  - Zero container testcontainers rimasti a fine task.
- **Asterisk:** resta figlio di `yggdrasil`; supervisione, unit systemd e OpenRC non cambiano.
- **Segreti e log**
  - I PIN e la password SMTP non compaiono mai in log, REST, pannello o TUI: si possono solo impostare.
  - Nessun log riporta numeri di telefono.
- **Accessi**
  - `*97`, `*98` e le sale con «raggiungibile da trunk» spento non sono raggiungibili da trunk.
  - Il tenant di una sessione di conferenza viene solo dagli argomenti di `Stasis()` scritti dal dialplan generato.
- **Valori**

  | Voce | Valore |
  |---|---|
  | PIN | 4-10 cifre |
  | durata massima del messaggio | 180 s, da 10 a 600 |
  | numero massimo di messaggi | 100, da 1 a 1000 |
  | `pollfreq` | 15 |
  | `maxlogins` | 3 |
  | ritentativi email | 1 min, 5 min, 30 min, 2 h, poi «fallito» |
  | scansione di sicurezza dello spool | 60 s |
  | partecipanti per sala | 50, da 2 a 200 |
  | tentativi di PIN della sala | 3 |
  | `TIMEOUT(absolute)` di una conferenza | 12 h |
  | codici | `*97` e `*98` |
  | lingua del tenant | `it` predefinita, oppure `en` |
- **Permessi**

  | Azione | Permesso |
  |---|---|
  | elenco dei messaggi | `Voicemail: Elenco`; il chiamante è mascherato senza PersonalData |
  | ascolto e download | in più PersonalData, con una voce di audit |
  | cancellazione | `Voicemail: Scrittura` |
  | comandi dal vivo delle conferenze | `Conferences: Scrittura` |
- **UI:** solo componenti rust-ui (`ListGrid`, `EditPageHeader`, `Toast`), tutta larghezza; screenshot chiaro e scuro, a 1440 e a 390, guardati.
- **Piano:** spuntare ogni casella appena il passo è fatto, sul piano nel checkout principale.

## Review Focus

1. **Email:** un messaggio arriva mentre SMTP è giù e poi `yggdrasil` si riavvia. Atteso: l'avviso parte una volta sola e il messaggio resta (test nel Task 5).
2. **Rinumerazione:** il pannello cancella `msg0000` mentre arriva un messaggio nuovo. Atteso: nessun file sovrascritto e nessun avviso duplicato (test nel Task 4).
3. **PIN:** il PIN è cambiato dal telefono e subito dopo c'è una rigenerazione. Atteso: resta il PIN nuovo (test nel Task 3).
4. **Moderatore:** esce l'unico moderatore mentre altri aspettano, con «chiudi la sala» spento. Atteso: i partecipanti tornano in attesa con la musica, nessuno resta in silenzio (test nel Task 7).
5. **Cancellazione:** si cancella un interno con messaggi nella casella. Atteso: la cartella è spostata in `deleted/`, mai cancellata (test nel Task 4).

---

### Task 1: Prova su Asterisk reale (cancello del piano)

**Files:**
- Create:
  - `packaging/test/sipp/spike-voicemail/`, sul modello di `spike-services/`: `run.sh`, `inside.sh`, `Dockerfile` e configurazione minima;
  - `docs/progress/tasks/2026-11-25-prova-voicemail-conferenze.md`.
- Modify: la spec, sezione nuova «Scostamenti decisi in esecuzione», solo se la prova cambia il design.

- [x] **Step 1: Provare `pollmailboxes=yes`, `pollfreq=15`.** Lasciare un messaggio da SIPp, cancellare i file a mano e verificare che SIPp (registrato con MWI) riceva un `NOTIFY` con `Messages-Waiting: no` entro 20 s.
- [x] **Step 2: Provare `externpassnotify`.** Cambiare il PIN da `VoiceMailMain` con DTMF da SIPp. Registrare gli argomenti passati al comando e se `voicemail.conf` viene riscritto.
- [x] **Step 3: Registrare il formato dei file `.txt` di un messaggio in Asterisk 22.11** (chiavi `origtime`, `callerid`, `duration`, `msg_id` se presente).
- [x] **Step 4: Provare in Stasis tre cose:**
  - raccolta del PIN via `ChannelDtmfReceived`;
  - bridge di attesa con `startMoh`;
  - spostamento di un canale da quel bridge a un bridge mixing.
- [x] **Step 5: Scrivere gli esiti nel documento.** Per ognuno dei casi 1-4 che fallisce, applicare la riserva della spec:
  - reload del modulo;
  - osservatore di `voicemail.conf`;
  - hash dei campi del `.txt`.

  Annotarla. Fermarsi solo se manca anche la riserva.
- [x] **Step 6: Commit** `test: prova di voicemail e conferenze su Asterisk reale`

### Task 2: Dominio — casella, sala, lingua, destinazioni, permessi

**Files:**
- Create:
  - `crates/yggdrasil-telephony/src/voicemail.rs`;
  - `crates/yggdrasil-telephony/src/conference.rs`.
- Modify:
  - `lib.rs`;
  - `migrations.rs` (versione 11);
  - `references.rs`: le sale nello spazio dei numeri, i riferimenti nuovi;
  - `route.rs`: `DestinationKind::{Voicemail, VoicemailMain, Conference}` e il campo `greeting`;
  - `settings.rs`: `language`;
  - `extension.rs`: opzioni `vm_on_no_answer`, `vm_on_busy`, `vm_on_unavailable`, predefinite `true`;
  - `crates/yggdrasil-acl/src/module.rs` e `seed.rs`: `Module::Voicemail` e `Module::Conferences`.
- Test:
  - `crates/yggdrasil-telephony/tests/voicemail.rs`;
  - `crates/yggdrasil-telephony/tests/conference.rs`.

**Interfaces:**
- Produces:
  - `pub struct VoicemailBox { extension, enabled: bool, pin: Secret, email: Option<String>, attach: bool, delete_after_email: bool, language: Option<Language>, max_seconds: u32, max_messages: u32, skip_pin_on_own_phone: bool }`;
  - `pub enum Greeting { Unavailable, Busy, None }`, che vale `u`, `b` e `s`;
  - `pub enum Language { It, En }`;
  - `pub struct ConferenceRoom { name, number, user_pin: Option<Secret>, admin_pin: Option<Secret>, max_members: u32, wait_for_admin: bool, end_on_admin_leave: bool, muted_on_join: bool, announce_count: bool, join_leave_sound: bool, music_class: Option<String>, trunk_reachable: bool }`.
- `Secret` è un newtype con `Serialize` verso MongoDB. Il `Debug` stampa `***`. Le viste REST non lo portano mai, e un tipo `SecretInput` vale «imposta» oppure «lascia com'è».
- Funzioni pure:
  - `pin_valid(&str) -> bool`;
  - `room_validation(&ConferenceRoom) -> Result<(), TelephonyError>`, che rende obbligatorio il PIN partecipante se `trunk_reachable`;
  - `pin_role(room, entered) -> Option<Role>`, con `enum Role { Admin, User }`.
- CRUD come `ring_group.rs`: `get_box`, `set_box`, `list_boxes`, `create_room`, `find_room`, `list_rooms`, `update_room`, `delete_room`.
- Store degli avvisi:
  - `enqueue_notification(db, key: &str, box, msg_meta) -> Result<bool, _>`, idempotente con indice unico su `key`;
  - `due_notifications(db, now)`;
  - `mark_sent`;
  - `mark_retry(db, key, attempt, next_at)`;
  - `mark_failed`.
- Store delle sessioni: `join_session`, `leave_session`, `set_muted`, `list_sessions(db, room: Option<&str>)`, `clear_sessions`.
- Validazione delle destinazioni:
  - `voicemail` verso una casella non attiva: errore;
  - `conference` verso una sala con `trunk_reachable = false` da una rotta in entrata o da un IVR raggiungibile da trunk: errore.

- [x] **Step 1: Scrivere i test falliti:**
  - `pin_must_be_4_to_10_digits`
  - `box_validation_enforces_ranges`
  - `secret_never_appears_in_debug_or_view`
  - `greeting_maps_to_voicemail_flags`
  - `room_validation_requires_pin_when_trunk_reachable`
  - `pin_role_picks_admin_then_user`
  - `rooms_share_the_number_space`
  - `voicemail_destination_needs_an_active_box`
  - `conference_destination_respects_trunk_reachable`
  - `notification_key_is_enqueued_once`
  - `acl_seed_includes_voicemail_and_conferences`
  - `tenant_language_defaults_to_it`
- [x] **Step 2: Eseguire `cargo test -p yggdrasil-telephony --test voicemail --test conference`: FAIL**
- [x] **Step 3: Implementare.** La migrazione 11 crea `voicemail_boxes`, `conference_rooms`, `voicemail_notifications` e `conference_sessions`, con gli indici unici e un `down` che li rimuove.
- [x] **Step 4: Eseguire i test: PASS.** Eseguire anche `cargo test -p yggdrasil-acl` e `cargo test -p yggdrasil-telephony`, una suite alla volta.
- [x] **Step 5: Commit** `feat: caselle vocali, sale di conferenza e permessi`

### Task 3: Generazione — `voicemail.conf`, MWI, dialplan

**Files:**
- Create: `crates/yggdrasil-telephony/src/config_gen_voicemail.rs`
- Modify:
  - `config_gen.rs`: `mailboxes=` sull'endpoint, ramo `DIALSTATUS` dopo il `Dial` dell'interno;
  - `config_gen_apps.rs`: destinazioni `voicemail`, `voicemail_main` e `conference`, e la casella come uscita finale del follow-me;
  - `config_gen_services.rs`: `*97`, `*98`, passaggio Stasis `conf`;
  - generazione dei file nel supervisore: `voicemail.conf` in `0640`;
  - reload di `app_voicemail.so` via `AriClient::reload_module`.
- Test: `crates/yggdrasil-telephony/tests/config_gen_voicemail.rs`

**Interfaces:**
- Produces: `render_voicemail_conf(tenants: &[TenantVoicemail]) -> String`.
  - `[general]` con `pollmailboxes=yes`, `pollfreq=15` e `maxlogins=3`; niente `externpassnotify` (Ruling 5: il PIN finirebbe in chiaro negli argomenti del processo).
  - Niente `mailcmd`.
  - Un context `tenant-{slug}` per tenant (Ruling 6).
  - Una riga `ext => pin,nome,,,attach=no|maxmsg=..|maxsecs=..` per casella attiva.
- Consumes: le funzioni del Task 2.

- [x] **Step 1: Scrivere i test falliti:**
  - `voicemail_conf_has_one_context_per_tenant`
  - `inactive_boxes_are_not_written`
  - `no_mail_command_is_written`
  - `endpoint_gets_mailboxes_only_with_an_active_box`
  - `no_answer_busy_unavailable_branch_to_the_right_greeting`
  - `disabled_options_skip_the_box`
  - `follow_me_ends_in_the_box`
  - `ring_group_does_not_fall_into_a_member_box`
  - `star97_and_star98_only_in_internal_contexts`
  - `trunk_cannot_reach_a_closed_room`
  - `conference_passes_slug_and_id_to_stasis`
  - `pin_changed_from_phone_survives_regeneration`

  L'ultimo usa il database: il PIN aggiornato dall'osservatore o dal comando è quello scritto.
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare.** `app_voicemail` riscrive da sé `voicemail.conf` quando il PIN cambia dal telefono (prova del Task 1). L'osservatore guarda la directory, non l'inode, e importa nel database i PIN cambiati. Prima di ogni generazione e subito prima della rename atomica, la generazione rilegge il file e importa i PIN cambiati. Nessun sottocomando e nessuna operazione sul socket della TUI.
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: generazione di voicemail, MWI e codici di accesso`

### Task 4: Spool — lettura, spostamento, cancellazione

**Files:**
- Create: `crates/yggdrasil-server/src/voicemail/spool.rs`, `mod.rs`
- Test: `crates/yggdrasil-server/tests/voicemail_spool.rs`, con uno spool finto su `tempdir`

**Interfaces:**
- Produces:
  - `pub struct VmMessage { id: String, folder: Folder, index: u32, caller: String, origtime: DateTime, duration_s: u32 }`, dove `id` è l'hash della chiave della spec §8.8;
  - `pub enum Folder { Inbox, Old }`;
  - `list(box) -> Vec<VmMessage>`;
  - `audio_path(box, id)`;
  - `move_to(box, id, Folder)`;
  - `delete(box, id)`;
  - `archive_box(box)`, che sposta la casella in `deleted/{ext}-{timestamp}`.
- Ogni operazione prende un lock per casella e rinumera come `app_voicemail`, cioè senza buchi.

- [x] **Step 1: Scrivere i test falliti:**
  - `lists_inbox_and_old_with_metadata`
  - `delete_renumbers_without_gaps`
  - `move_to_old_keeps_the_id`
  - `concurrent_delete_and_new_message_do_not_overwrite`
  - `deleting_the_extension_archives_the_box`
  - `id_survives_renumbering`
- [x] **Step 2: Eseguire `cargo test -p yggdrasil-server --test voicemail_spool`: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: lettura e gestione dello spool delle caselle`

### Task 5: Avvisi email

**Files:**
- Create: `crates/yggdrasil-server/src/voicemail/notify.rs`, `mailer.rs`
- Modify:
  - `Cargo.toml` del server: `lettre` con `tokio1-rustls-tls`, `builder` e `smtp-transport`, senza `native-tls`; `notify`;
  - `crates/yggdrasil-telephony/src/settings.rs`: `SmtpSettings` per tenant e della piattaforma; `EmailTemplate` con il predefinito italiano;
  - avvio dei task in `lifecycle.rs`.
- Test: `crates/yggdrasil-server/tests/voicemail_notify.rs`, con un server SMTP finto in-process su `127.0.0.1` scritto nel test, senza dipendenze esterne.

**Interfaces:**
- Produces:
  - `SmtpSettings { host, port, security: SmtpSecurity, user, password: Secret, from }`;
  - `enum SmtpSecurity { StartTls, Tls, None }`, con predefinito `StartTls`;
  - `send_test(tenant) -> Result<(), MailError>`;
  - task `run_voicemail_notifier`: osservatore più scansione ogni 60 s, che accoda poi spedisce con i ritentativi della tabella dei vincoli;
  - `render_template(template, meta) -> (subject, body)` con `{mailbox}`, `{caller}`, `{duration}`, `{date}`.

- [x] **Step 1: Scrivere i test falliti:**
  - `new_message_sends_one_email_with_attachment`
  - `smtp_down_retries_then_fails_and_keeps_the_message`
  - `restart_does_not_resend`
  - `delete_after_email_only_on_success`
  - `tenant_without_smtp_uses_platform_then_not_configured`
  - `template_placeholders_are_filled`
  - `logs_never_contain_the_caller_or_the_password`
- [x] **Step 2: Eseguire i test: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: Eseguire i test: PASS**
- [x] **Step 5: Commit** `feat: avvisi email dei messaggi vocali`

### Task 6: Client ARI — quello che manca per le conferenze

**Files:**
- Modify: `crates/yggdrasil-ari/src/client.rs`, `bridges.rs`, `stasis.rs`
- Test: `crates/yggdrasil-ari/tests/`, con il fake ARI esistente

**Interfaces:**
- Produces, solo ciò che il Task 1 ha mostrato mancante fra:
  - `mute(channel, direction)` e `unmute`;
  - `start_moh` su bridge (`POST /bridges/{id}/moh`) e `stop_moh_bridge`;
  - `play_on_bridge`;
  - `StasisEvent::{BridgeEntered, BridgeLeft}`, se servono.

- [x] **Step 1: Scrivere i test falliti per ogni chiamata aggiunta:**
  - `mute_hits_the_expected_path`
  - `bridge_moh_hits_the_expected_path`
  - `play_on_bridge_hits_the_expected_path`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-ari`: PASS**
- [x] **Step 5: Commit** `feat: ARI per le conferenze`

### Task 7: Runtime — conferenze

**Files:**
- Create: `crates/yggdrasil-server/src/call_services/conference.rs`
- Modify:
  - `call_services/mod.rs`: servizio `conf` nel dispatcher;
  - `reconcile.rs`: sale ricostruite da `GET /bridges` e da `conference_sessions`.
- Test: in `crates/yggdrasil-server/tests/`, sul modello dei test di paging del pezzo 4

**Interfaces:**
- Produces:
  - `conference::join(Session, room_id)`;
  - comandi `mute(room, channel)`, `unmute`, `kick`, `lock`, `end` per i servizi del Task 8.
- Bridge `ygg-conf-{slug}-{id}` e bridge di attesa `ygg-confwait-{slug}-{id}`.

- [x] **Step 1: Scrivere i test falliti:**
  - `pin_three_wrong_attempts_hangs_up`
  - `admin_pin_joins_as_admin`
  - `no_pins_joins_directly`
  - `waits_for_admin_with_music`
  - `last_admin_leaving_sends_back_to_waiting`
  - `last_admin_leaving_ends_when_configured`
  - `full_room_is_refused`
  - `muted_on_join_for_users_only`
  - `dtmf_1_toggles_self_mute`
  - `admin_star_locks_the_room`
  - `reconnect_keeps_the_room_alive`
  - `startup_clears_stale_sessions`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare.** Il bridge della sala si crea con `type=mixing,dtmf_events`: senza, con due canali Asterisk passa a `native_rtp` e i DTMF non arrivano (prova del Task 1). I canali sono identificati dal record di sessione. Il conteggio dei presenti si annuncia con i prompt `conf-thereare` e `conf-peopleinconf`, o i loro equivalenti presenti nel tarball.
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-server --test <file>`: PASS**
- [x] **Step 5: Commit** `feat: sale di conferenza in Stasis`

### Task 8: Servizi, REST e registro chiamate

**Files:**
- Create: `crates/yggdrasil-server/src/services/voicemail.rs`, `conferences.rs`, i moduli REST relativi sul modello di `parking.rs`
- Modify:
  - CDR: passi `voicemail`, `voicemail_access` e `conference` con le etichette «Casella vocale», «Accesso alla casella» e «Conferenza»;
  - marker `YggStep` nel dialplan;
  - `services/settings`: SMTP, modello e lingua;
  - audit per ascolto e download.
- Test: `crates/yggdrasil-server/tests/voicemail_api.rs`, `conferences_api.rs`

- [x] **Step 1: Scrivere i test falliti:**
  - `box_get_never_returns_the_pin`
  - `messages_list_masks_caller_without_personal_data`
  - `listening_needs_personal_data_and_is_audited`
  - `delete_needs_write`
  - `room_get_never_returns_pins`
  - `live_view_masks_numbers`
  - `mute_kick_need_write`
  - `cross_tenant_is_404`
  - `smtp_password_is_write_only`
  - `cdr_shows_voicemail_and_conference_steps`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare**
- [x] **Step 4: PASS**
- [x] **Step 5: Commit** `feat: servizi e REST di voicemail e conferenze`

### Task 9: Pannello web

**Files:**
- Create: `crates/yggdrasil-ui/src/pages/voicemail.rs`, `conferences.rs`, `voicemail_box.rs` (sezione dell'interno)
- Modify:
  - `pages/settings.rs`: sezione «Email» e lingua;
  - `call_apps.rs`: testi e validazioni condivisi;
  - `destination.rs`: i tre tipi nuovi;
  - server glue in `crates/yggdrasil-server/src/ui_voicemail.rs`;
  - menu «Telefonia».
- Test: i test di pagina esistenti (`pages_forbidden_without_module`, `no_raw_controls`) estesi.

- [x] **Step 1: Scrivere i test falliti:**
  - `voicemail_pages_render_for_admin`
  - `pages_forbidden_without_module`, esteso ai moduli nuovi e alle server fn di salvataggio
  - `pin_field_is_write_only`
  - `player_only_with_personal_data`
  - `destination_picker_offers_voicemail_and_conference`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare con i soli componenti rust-ui.** Il lettore audio è quello già usato dalla libreria audio del pezzo 3.
- [x] **Step 4: PASS**
- [x] **Step 5: Screenshot chiaro e scuro, a 1440 e a 390,** delle pagine nuove e della sezione dell'interno, in `target/tmp/ui-shots-vm/`, e guardarli.
- [x] **Step 6: Commit** `feat: pagine di voicemail e conferenze`

### Task 10: TUI

**Files:**
- Create: `crates/yggdrasil-tui/src/ui/voicemail.rs`, `conferences.rs`
- Modify: `protocol.rs`, `ui/mod.rs`, `shell.rs`, `manage.rs`, `app.rs`, `crates/yggdrasil-server/src/tui_channel/dispatch.rs`

- [x] **Step 1: Scrivere i test falliti:**
  - `voicemail_list_renders_masked`
  - `delete_message_needs_write`
  - `conference_live_mute_and_kick`
  - `dispatch_enforces_permissions`
- [x] **Step 2: FAIL**
- [x] **Step 3: Implementare.** Nessuna riproduzione audio nella TUI.
- [x] **Step 4: Eseguire `cargo test -p yggdrasil-tui`, poi `-p yggdrasil-server`: PASS**
- [x] **Step 5: Commit** `feat: voicemail e conferenze nella TUI`

### Task 11: Prova end-to-end e documenti

**Files:**
- Create: gli scenari in `packaging/test/sipp/`; un server SMTP finto nel container, in Python con la sola libreria standard (`asyncio`).
- Modify:
  - `packaging/test/in-container-test.sh`, sezione `16k`;
  - `packaging/README.md`;
  - `docs/roadmap.md`;
  - `docs/progress/JOURNAL.md`;
  - `docs/progress/STATE.md`.

- [x] **Step 1: Scrivere la sezione 16k** con tutti i casi del §7 della spec.
- [x] **Step 2: Eseguire `YGGDRASIL_SIGNING_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.priv packaging/build-release.sh`.** Atteso: exit 0.
- [x] **Step 3: Eseguire `YGGDRASIL_VERIFY_KEY=$HOME/.config/yggdrasil-dev/asterisk-signing.pub packaging/install-test.sh debian-12`.** Atteso: exit 0 e sezione 16k verde.
- [x] **Step 4: Lo stesso su `alpine-3.22`.**
- [x] **Step 5: Eseguire `cargo test --workspace`, clippy e fmt.** Atteso: 0 falliti.
- [x] **Step 6: Aggiornare README, roadmap, JOURNAL e STATE** con esiti e limiti reali.
- [x] **Step 7: Commit** `test: prova end-to-end di voicemail e conferenze`
