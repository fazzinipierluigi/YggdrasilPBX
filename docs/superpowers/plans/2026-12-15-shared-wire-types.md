# Tipi condivisi `yggdrasil-wire` — piano di implementazione

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** una sola definizione per ogni struttura dati oggi copiata fra server, UI e TUI, in un crate foglia `crates/yggdrasil-wire`, senza cambiare un byte del JSON in uscita.

**Architecture:** `yggdrasil-wire` (serde, `time`, feature `openapi` con utoipa) non dipende da nessun crate del workspace; server, telephony, UI e TUI dipendono da lui e ri-esportano i tipi dal percorso di prima con `pub use`. Ogni dominio si sposta dietro un test di invarianza del JSON scritto prima, e dietro il confronto dello schema OpenAPI.

**Tech Stack:** Rust 2024, serde, time 0.3, utoipa 5 (opzionale), axum/Leptos 0.8, ratatui.

**Spec:** `docs/superpowers/specs/2026-12-15-shared-wire-types-design.md` (decisioni 1-13). Censimento: `.superpowers/sdd/2026-12-14-audit-cleanup/task-11-census.md`. Questo piano è il Task 11 di `docs/superpowers/plans/2026-12-14-audit-cleanup.md`: i suoi task W1…W6 sono le sotto-caselle del Task 11 là.

## Global Constraints

- Valgono tutte le Global Constraints di `.superpowers/sdd/2026-12-14-audit-cleanup/global-constraints.md` (worktree con `target` proprio, commit in italiano senza attribuzione AI, test solo con `flock … packaging/dev/test.sh -p <crate> <filtro>` in primo piano, fmt `--check`, clippy `-D warnings`, `cargo check --workspace --bins`).
- `yggdrasil-wire`: nessuna dipendenza del workspace; dipendenze ammesse solo `serde`, `time` (`default-features = false`, feature `formatting`, `parsing`), `utoipa` opzionale dietro la feature `openapi`. Niente `chrono`, `bson`, `mongodb`, `tokio`, `leptos`.
- Deve compilare per `wasm32-unknown-unknown` (`packaging/ui/build-site.sh` se il target non è installato).
- JSON in uscita (REST v1, server function della UI, canale della TUI) identico byte per byte; schema OpenAPI identico, nomi dei componenti compresi.
- Nome del tipo unito: quello del server se deriva `ToSchema`, altrimenti quello della UI. Niente `type` alias per il nome perdente.
- Unire due tipi solo se serializzano uguale sugli stessi dati, attributi serde compresi; altrimenti restano separati e si annota il motivo nel report.
- Restano separati: i ~111 tipi della UI con conversione vera e i tipi della UI con segreti nascosti (`*_set`, `url_masked`).
- La TUI resta tollerante in lettura con attributi solo di lettura (`#[serde(default)]`, `#[serde(other)]`); se servirebbe cambiare un tipo pubblico, il campo resta rigido e si annota.
- `yggdrasil-shared` non si tocca.

## Review Focus

1. Date con e senza millisecondi e date `None`: `Timestamp` deve dare lo stesso testo di `bson::DateTime::try_to_rfc3339_string` (W1, test `timestamp_matches_bson`).
2. TUI vecchia contro servizio nuovo durante un aggiornamento: un campo in più non deve far fallire lo schermo; un valore enum sconosciuto lo fa fallire solo sui tipi con `ToSchema` (decisione 13), altrove no (W2, test `phone_row_tolerates_unknown_fields`).
3. Utente TUI senza permesso di scrittura: non deve ricevere `url`/`tftp_url` col token (W2, test `settings_without_write_has_no_token`).
4. MAC dal provisioning con spazi (nome di file, user agent): deve essere trattato come oggi, cioè rifiutato (W1, test `mac_parse_does_not_trim`).
5. Un `Op` della TUI aggiunto in futuro senza tipo condiviso: il test di contratto deve accorgersene (W5, test `every_op_is_covered`).

---

### Task W1: crate `yggdrasil-wire`, `Timestamp`, nucleo del MAC, prove di invarianza

**Files:**
- Create: `crates/yggdrasil-wire/Cargo.toml`, `crates/yggdrasil-wire/src/lib.rs`, `crates/yggdrasil-wire/src/timestamp.rs`, `crates/yggdrasil-wire/src/mac.rs`
- Modify: `Cargo.toml` (membro e `[workspace.dependencies]`: `yggdrasil-wire`, `time = { version = "0.3.55", default-features = false }`), `crates/yggdrasil-ui/Cargo.toml` (`time` dal workspace), `crates/yggdrasil-telephony/src/provisioning/mac.rs`, `crates/yggdrasil-ui/src/phones.rs:1412`
- Test: `crates/yggdrasil-wire/src/timestamp.rs` (unit), `crates/yggdrasil-server/tests/it/wire_invariance.rs` (nuovo modulo di `tests/it/main.rs`)

**Interfaces:**
- Produces: `yggdrasil_wire::Timestamp(pub i64)` (millisecondi Unix) con `Serialize`/`Deserialize` in RFC 3339; `yggdrasil_wire::mac::mac_digits(text: &str) -> Option<String>` (12 cifre minuscole, nessun `trim`); feature `openapi`; modulo di test `wire_invariance` con l'helper `fn openapi_dump() -> String` e la costante del file di riferimento.

- [x] **Passo 1: test di `Timestamp` contro bson.** In `wire_invariance.rs`, `timestamp_matches_bson`: per `0`, `1_700_000_000_000`, `1_700_000_000_123`, `-1_000`, `253_402_300_799_999` confronta `serde_json::to_string(&Timestamp(ms))` con `format!("\"{}\"", bson::DateTime::from_millis(ms).try_to_rfc3339_string().unwrap())`; e `Option<Timestamp>::None` → `null`. Round trip: `from_str(to_string(t)) == t`.
- [x] **Passo 2: test del MAC.** Unit in `mac.rs`: `mac_digits("80:5E:C0:AA:16:01") == Some("805ec0aa1601")`, `"80-5e-c0-aa-16-01"` e `"805e.c0aa.1601"` idem, `" 80:5e:c0:aa:16:01"` → `None`. In telephony `mac_parse_does_not_trim`: `Mac::parse(" 805ec0aa1601").is_err()`. In UI: `parse_mac(" 80-5E-C0-AA-16-01 ") == Ok("80:5e:c0:aa:16:01")` (resta com'è oggi).
- [x] **Passo 3: dump OpenAPI di riferimento.** `openapi_dump()` prende lo schema servito da `/api/v1/openapi.json` (come fa `api_v1_docs.rs`) e lo normalizza con `serde_json::to_string_pretty`; un test `#[ignore]` `write_openapi_reference` lo scrive in `target/tmp/openapi-before.json` sul codice di partenza. Si lancia una volta ora; il file serve ai task W2-W6 (si rigenera se manca, dal commit base del Task 11).
- [x] **Passo 4: crate e implementazioni.** `Timestamp` con `time::OffsetDateTime` e `Rfc3339` (frazioni come bson: verificate dal passo 1); `Mac::parse` di telephony e `mac_digits` della UI chiamano `yggdrasil_wire::mac::mac_digits` (la UI fa `trim` prima). Firme ed errori di `Mac::parse` e `parse_mac` invariati. Dove il server riceve un MAC da un utente (corpi della REST v1 e richieste della TUI, non provisioning né TFTP) si applica `trim()` prima di `Mac::parse`; test `rest_mac_with_spaces_is_accepted` in `wire_invariance.rs` (POST di un telefono con `" 80:5e:c0:aa:16:01 "` → 201).
- [x] **Passo 5: verifiche.** `test.sh -p yggdrasil-wire`, `-p yggdrasil-telephony mac`, `-p yggdrasil-ui phones`, `-p yggdrasil-server wire_invariance`; `cargo check -p yggdrasil-wire --target wasm32-unknown-unknown` (o build-site). fmt, clippy, `check --bins`. Commit.

### Task W2: dominio telefoni (V-01)

**Files:**
- Create: `crates/yggdrasil-wire/src/phones.rs`
- Modify: `crates/yggdrasil-server/src/services/phones.rs:79-520` (tipi `PhoneRow`, `FetchView`, `RefusedView`, `LineView`, `PhoneDetail`, `DirectoryFetchView`, `PhoneDirectoryView`, `DirectoryUrlView`, `ProvisioningView`, `UnknownRow` e i tipi dei loro campi), telephony (`Vendor`, `FetchScheme`, `ExtraLine` in `provisioning/model.rs:56`, `PhoneOverrides` ed `EffectiveSettings` in `settings.rs:48,72` e i loro enum), `crates/yggdrasil-server/src/tui_channel/phones.rs`, `crates/yggdrasil-tui/src/ui/phones.rs` (via i 13 `*Item`)
- Test: `crates/yggdrasil-server/tests/it/wire_invariance.rs`, `crates/yggdrasil-tui/tests/it/` (modulo phones esistente)

**Interfaces:**
- Consumes: `Timestamp`, `openapi_dump()` (W1).
- Produces: `yggdrasil_wire::phones::{PhoneRow, FetchView, RefusedView, LineView, PhoneDetail, DirectoryFetchView, PhoneDirectoryView, DirectoryUrlView, ProvisioningView, UnknownRow, Vendor, FetchScheme, ExtraLine, PhoneOverrides, EffectiveSettings, …}`, ri-esportati da `services::phones` e da telephony ai percorsi di oggi; `yggdrasil_wire::phones::mask_url(&str) -> String` (spostata da `prov::mask_url`, che la ri-esporta).

- [x] **Passo 1: test di invarianza.** `phones_json_unchanged`: un esempio pieno e uno con tutti gli `Option` a `None` per ogni tipo dell'elenco, serializzato e confrontato con il JSON atteso scritto a mano nel test (date con e senza millisecondi). Deve passare sul codice di oggi.
- [x] **Passo 2: test della TUI.** `phone_row_tolerates_unknown_fields`: la TUI decodifica in `PhoneRow` un JSON con un campo in più e senza `last_directory_at`; `phone_list_shows_last_directory`: lo schermo dei telefoni riceve `last_directory_at` (oggi perso). `settings_without_write_has_no_token` nel `tui_channel` del server: un utente con `Phones: Lettura` non vede mai il token: `url`/`tftp_url` arrivano mascherati (`********`), come oggi (deve passare già oggi).
- [x] **Passo 3: spostamento.** I campi `bson::DateTime` diventano `Timestamp` (conversioni `From` nel server); `serialize_with = "date"` sparisce dove `Timestamp` lo sostituisce; `#[schema(value_type = Option<String>, format = DateTime)]` resta per lo schema. Il `Debug` che maschera resta sul tipo. I 13 `*Item` della TUI si cancellano e la TUI usa i tipi di `yggdrasil-wire`; dove oggi legge un enum come testo, usa `as_str()`.
- [x] **Passo 4: verifiche.** `wire_invariance`, `api_v1_phones`, `api_v1_docs`, `tui_channel`, `ui_phones` del server; `-p yggdrasil-tui`; `-p yggdrasil-telephony provisioning`. Dump OpenAPI dopo e `cmp target/tmp/openapi-before.json` → identici. fmt, clippy, `check --bins`, WASM. Commit.

### Task W3: file dei telefoni, tasti, firmware, provisioning di piattaforma

**Files:**
- Create: `crates/yggdrasil-wire/src/{phone_files,phone_keys,firmware,provisioning}.rs`
- Modify: i tipi del server e di telephony accoppiati agli `*Item` di `crates/yggdrasil-tui/src/ui/{phone_files,phone_keys,firmware,provisioning}.rs` (elenco completo nel censimento, sezione B2); `tui_channel/phones.rs`
- Test: `wire_invariance.rs`, test della TUI di quei quattro schermi

**Interfaces:**
- Consumes: W1, W2 (`Vendor`, `Timestamp`).
- Produces: `yggdrasil_wire::{phone_files, phone_keys, firmware, provisioning}::*` con i nomi del server (es. `FileTemplateRow`, `TemplateFailureView`, `FileTemplateView`, `TemplateError`, `TemplatePreview`, `FirmwareWarning`, `FirmwareRow`, `FirmwareDetail`, `ExpansionRow`, `ModelRow`, `KeyWarning`, `PhoneKeysView`, `TemplateView`, `TemplateRow`, `FirmwareReference`, `EntryRow`, `LibraryView`).

- [x] **Passo 1: test di invarianza** `phone_files_json_unchanged`, `phone_keys_json_unchanged`, `firmware_json_unchanged`, `provisioning_json_unchanged`, stessa forma del W2 passo 1; passano sul codice di oggi.
- [x] **Passo 2: test della TUI** `key_warning_unknown_kind_is_skipped`: un avviso con un tipo sconosciuto viene scartato come oggi (variante `#[serde(other)]` solo se l'enum non deriva `ToSchema`; altrimenti il test documenta il comportamento rigido e il caso va nel report).
- [x] **Passo 3: spostamento** come W2 passo 3; i 20 `*Item` (più `KindItem`, `ActionItem`) si cancellano. Un tipo che porta logica usata dalla generazione della configurazione lascia la logica in telephony come funzione libera o trait.
- [x] **Passo 4: verifiche** come W2 passo 4, con i filtri `api_v1_phone`, `api_v1_platform_provisioning`, `ui_phones`, `ui_firmware`, `tui_channel`. Commit.

### Task W4: segreteria, registrazioni, conferenze

**Files:**
- Create: `crates/yggdrasil-wire/src/{voicemail,recordings,conferences}.rs`
- Modify: `services/voicemail.rs:83,92`, `services/recordings.rs:30,49,295`, `services/conferences.rs:190,205`, telephony `conference.rs:46,119`, `tui_channel/recordings.rs:131-139`, `crates/yggdrasil-tui/src/protocol.rs:1128-1259`
- Test: `wire_invariance.rs`, `tests/it/tui_channel.rs`

**Interfaces:**
- Produces: `yggdrasil_wire::voicemail::{BoxSummary, MessageRow}`, `yggdrasil_wire::recordings::{RecordingView, RecordingsPage, RecordingSettings, RecordingsOverview}`, `yggdrasil_wire::conferences::{ConferenceRoomView, Role, LiveParticipant, ConferenceLive}`.

- [x] **Passo 1: test di invarianza** `voicemail_json_unchanged`, `recordings_json_unchanged`, `conferences_json_unchanged`; `recordings_overview_json_unchanged` confronta la nuova struct `RecordingsOverview` con il JSON che oggi produce la `json!` di `tui_channel/recordings.rs:131` sugli stessi dati.
- [x] **Passo 2: spostamento.** Le 8 copie di `protocol.rs` si cancellano; il server costruisce `RecordingsOverview` al posto della `json!`; il `debug_assert!` sparisce. `VoicemailBoxRow` della UI resta separato se la regola 4 lo esclude (annotare).
- [x] **Passo 3: verifiche** con i filtri `api_v1_conferences`, `api_v1_voicemail`, `api_v1_recordings`, `tui_channel`, `ui_voicemail`, `ui_recordings`, `-p yggdrasil-tui`, dump OpenAPI identico. Commit.

### Task W5: test di contratto della TUI

**Files:**
- Create: `crates/yggdrasil-server/tests/it/tui_contract.rs` (modulo di `tests/it/main.rs`)
- Modify: nessun file di `src/` salvo correzioni che il test riveli (ognuna nel report)

**Interfaces:**
- Consumes: i tipi di W2-W4 e i tipi della TUI.
- Produces: `every_op_is_covered`, `op_responses_decode_in_tui_types`.

- [x] **Passo 1:** `op_responses_decode_in_tui_types`: per ogni `Op` di `yggdrasil_tui::protocol::Op` che restituisce dati, esegue la richiesta reale sul canale (come `tests/it/tui_channel.rs`) e decodifica la risposta nel tipo che la TUI usa per quell'`Op`. La tabella `Op` → tipo è un `match` esaustivo senza `_`, così un `Op` nuovo non compila finché non ha la sua riga.
- [x] **Passo 2:** `every_op_is_covered`: il `match` di passo 1 è la prova; il test verifica in più che ogni `Op` con risposta sia stato eseguito almeno una volta.
- [x] **Passo 3:** verifiche `tui_contract`, `tui_channel`; fmt, clippy. Commit.

### Task W6: gemelli UI-server e involucri

**Files:**
- Create: moduli di `yggdrasil-wire` per i domini toccati (stessi nomi di `crates/yggdrasil-ui/src/server/`)
- Modify: `crates/yggdrasil-ui/src/server/*.rs`, `crates/yggdrasil-server/src/ui_*.rs` e le sorgenti dei gemelli (es. `services/classes.rs:21` `ClassInfo` ↔ `ClassRow`/`ClassDetail`; `services/queue_agents.rs:41` `AgentLive` ↔ `QueueAgentRow`; telephony `RuleSettings` ↔ `RuleView`; `WebhookNetwork` ↔ `WebhookNetworkRow`; `TenantTlsUse` ↔ `SipTlsUseRow`; `LinkedUser` ↔ `LinkedUserView`; i contatori di `ui_dashboard.rs`)
- Test: `wire_invariance.rs`, test esistenti `ui_*` del server e `-p yggdrasil-ui`

**Interfaces:**
- Consumes: W1 (`Timestamp`, `openapi_dump`).
- Produces: un tipo per coppia in `yggdrasil_wire::<dominio>`; `yggdrasil_ui::server::<dominio>` lo ri-esporta col nome scelto dalla regola del nome.

- [x] **Passo 1: elenco verificato.** Per ognuno dei ~34 gemelli del censimento (sezione D) e degli involucri i cui figli sono tutti tipi di `yggdrasil-wire`, applicare la regola di unione; scrivere nel report la tabella «unito / scartato con motivo».
- [x] **Passo 2: test di invarianza** `ui_twins_json_unchanged`: per ogni tipo dell'elenco «unito», esempio serializzato nella forma del server e in quella della UI, confrontato col JSON atteso; passa sul codice di oggi.
- [x] **Passo 3: spostamento** un dominio per commit; le funzioni `ui_*` che copiavano campo per campo diventano un passaggio diretto. Le costanti `crate::` che un tipo spostato usa (es. `crate::call_apps::VM_DEFAULT_RING`) vanno in `yggdrasil-wire` solo se fanno parte del contratto, altrimenti il valore si passa da fuori.
- [x] **Passo 4: verifiche** `-p yggdrasil-ui` (compresi `rust_ui_lock`, `no_raw_controls`), filtri `ui_` e `api_v1` del server, `-p yggdrasil-tui`, WASM con build-site, dump OpenAPI identico. Commit; nel report il conteggio dei tipi tolti.
