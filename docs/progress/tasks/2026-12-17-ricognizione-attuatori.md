# Ricognizione del motore dei passi e degli attuatori (Fase 5, pezzo 2, Task 2)

Data: 2026-12-17. Spec: `docs/superpowers/specs/2026-12-17-phase5-engine-actuators-design.md`.
Piano: `docs/superpowers/plans/2026-12-17-phase5-engine-actuators.md`, Task 2. Le ricerche strutturali
sono fatte con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`), i letterali
con grep.

## 1. Codice

| Cosa | Dove | Nota per i Task successivi |
|---|---|---|
| `Destination`, `DestinationKind`, `Greeting`, `QUEUE_PRIORITY_RANGE` | prima `telephony/src/route.rs` (225-300) e `voicemail.rs` (144-160); ora `yggdrasil-wire/src/destination.rs`, riesportati dagli stessi percorsi | Spostamento fatto. `Greeting::flag` (puro) è rimasto con il tipo. Il commento di documentazione è identico: lo schema OpenAPI è uguale salvo `actuator`. |
| Chiamanti di `Destination::target` | `conference.rs`, `secretary_filter.rs`, `follow_me.rs`, `queue.rs` (2), `ring_group.rs`, `ivr.rs` (2), `parking.rs`, `route.rs`, `references.rs` (2), più `server/src/services/mod.rs` (`destination_blockers`) | Tutti passati a `references::target_of`. I `match` esaustivi su `DestinationKind` da aggiornare erano `route::ensure_destination_exists`, `config_gen::InboundTargets::steps`, `config_gen_apps::{exists, destination_goto}` e, nel server, `ui_call_apps::{kind_value, from_form}` e `ui_routes::{kind_to_ui, destination_from_form}`. |
| Dove nasce il dialplan degli IVR | `telephony/src/config_gen.rs:4363` `apps::AppTargets::new(...)` e `:4472` `apps.ivr_dialplan(ivr)`; `AppTargets` in `config_gen_apps.rs:306`, `exists` `:451`, `or_hangup` `:489`, `steps` `:543` | Task 4: caricare gli attuatori in `AppTargets` (campo nuovo) e generare i context accanto agli IVR. Oggi `exists(Actuator)` è falso, quindi `or_hangup` riaggancia con un `warn`. `destination_goto(Actuator)` scrive già `Goto(actuator_context,s,1)`. |
| Servizi di chiamata (Task 6) | `server/src/call_services/mod.rs`: `Session` (542), `to_fallback` (615), `tenant_db` (593), `dispatch` (647), `run_call_services` (794); `reconcile::reconcile` (`reconcile.rs:93`); i finti stanno in `tests/it/services_fake/mod.rs` | La nuova applicazione Stasis `yggdrasil-heimdall` sta in `src/flows/` e riusa `tenant_db` e il modello di `reconcile`. |
| HTTP in uscita (Task 6) | `webhooks/net.rs`: `check_addresses` (286), `origin` (311), `ClientCache::client_for` (437), `literal_ip`; `WebhooksShared` in `webhooks/mod.rs:115` | `origin()` è l'unica parte dell'URL ammessa nei log. |
| Mascheramento dei numeri (Task 7) | `services/active_calls.rs:78` `mask_call(call, country)` | Il registro delle esecuzioni usa la stessa funzione di mascheramento (non c'è un'altra nel registro chiamate). |
| Nome del chiamante | `contacts/lookup.rs:436` `lookup_name` | |
| Fuso del tenant | `telephony/src/settings.rs`, campo `timezone` (predefinito `default_timezone`) | Per `now.*` del Task 3. |
| `ApiError` e le righe | `api_v1/error.rs`: campo `rows: Option<Vec<Value>>`, costruttore `ApiError::import_rejected(rows)` | `ServiceError::StepsInvalid` → 422 `validation`, `field: "steps"`, `rows` come i tasti dei telefoni (Ruling P11). |
| Navigazione del pannello | `yggdrasil-ui/src/layout.rs`: `Section::Vault` (156, 196, 236), gruppo `crate::vault::NAV_GROUP`, `tenant_nav_groups` (~505) | «Automazioni» esiste già per «Credenziali»; «Attuatori» va dopo (Task 8). |

## 2. Prove end-to-end (`packaging/test/in-container-test.sh`)

- **f5a**: dichiarata alla riga 25112, prerequisito `f4a` (mappa `deps`, riga 530; elenco `known`, 532);
  gira dopo la `f4n` con login propri (`f5a_login_admin`, `f5a_login_reader`).
- **Aiuti `v_*`** (riga ~2100): `v_v1 <prefisso> <nome> <metodo> <percorso> <cookie> [JSON]`, `v_get`,
  `v_login`, `v_call` (cookie o Bearer da file), `v_dial <prefisso> <tel|prov> <telefono> <numero>`.
- **Segreto e log**: la f5a crea il segreto con `POST /api/v1/vault/secrets` e legge il giornale con
  `svc_logs` (riga 228: `journalctl -u yggdrasil` con systemd, il file con OpenRC) più `mongo_rec` per il
  dump di MongoDB.
- **Destinatario HTTP su `SIPP_ALT_IP`**: la f4k lo avvia con
  `sipp_relay alt pystart f4k-rx whreceiver.py <porta http> <porta https> <cert> <chiave> <segreti> <comandi> -`
  (riga 21369); `SIPP_ALT_IP` è dichiarato obbligatorio alla riga 469.
- **Scenari SIPp con audio e BYE dal server**: `call-closed-by-pbx.xml` (chiamata chiusa dal PBX, usata da
  `sv_call`/`sv_call_bg` per numeri come 751, 780).
- **Audio nella libreria**: la 16c definisce `ca_upload <nome> <file>` (riga 3743: `POST /api/v1/sounds` e
  `PUT /api/v1/sounds/<nome>/file`), con `benvenuto` (WAV 16 kHz) e `avviso` (MP3).
- Toccato in questo Task: la f4b contava 21 moduli concedibili alle applicazioni, ora 22 (con `Actuators`).

## 3. Scostamenti dalla spec e scelte del Task

1. **`Step` si legge attraverso `StepIn`**: una variante unitaria di un'enum con tag interno accetta campi
   in più (`{"type":"hangup","x":1}`), contro «campo sconosciuto → 422». `Step` deriva `Serialize` con
   il tag e `Deserialize` con `#[serde(from = "StepIn")]`, dove `Hangup` è una struttura vuota con
   `deny_unknown_fields`. La forma JSON è quella della spec.
2. **`ActuatorLimits` sta in `yggdrasil-wire::actuators`** (serve a `ActuatorDetail`/`ActuatorInput`) e
   telephony lo riesporta da `actuator`: un solo tipo.
3. **`find_actuator`** (lettura per numero) arriva già qui in `telephony::actuator`: serve a
   `ensure_destination_exists` perché una destinazione `actuator` non resti accettata senza controllo.
4. **UI e TUI**: il pannello e la TUI hanno un proprio `DestinationType`; ha ora la variante `Actuator`
   («Attuatore», `actuator`, pagina `/admin/actuators/{numero}`), **non** in `DestinationType::ALL`: il
   selettore la offrirà con i Task 8 e 9. Fino ad allora una rotta con destinazione attuatore si mostra
   con l'etichetta «Attuatore» nel pannello e non si può scegliere.
5. **Dipendenze di heimdall** come da brief; `yggdrasil-vault`, `regex` e `jiff` non sono ancora usati
   (arrivano con i Task 3 e 5): cargo avvisa «unused dependency» finché non servono.
6. Lo schema OpenAPI di riferimento è stato preso sul commit di partenza con `write_openapi_reference`
   (`target/tmp/openapi-before.json`); il test durevole `destination_schemas_unchanged_except_actuator` ne
   porta le tre parti (`Destination`, `DestinationKind`, `Greeting`) scritte nel codice.
