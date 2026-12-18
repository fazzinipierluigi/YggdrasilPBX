# Ricognizione per `muspell` (Fase 5, pezzo 4a, Task 2, Step 1)

Data: 2026-12-18. Spec: `docs/superpowers/specs/2026-12-17-phase5-muspell-js-design.md` (§5).
Ricerche strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`),
letterali con grep.

## Motore

- `yggdrasil_heimdall::engine::run(input: RunInput, call: &dyn CallPort, http: &dyn HttpPort,
  secrets: &dyn SecretPort) -> (RunEnd, Vec<StepRecord>)` (`engine.rs:87`). Chiamanti fuori dai
  test unitari: `crates/yggdrasil-server/src/flows/session.rs:273` (unico punto di produzione) e i
  test di `crates/yggdrasil-heimdall/tests/runs.rs`. La firma con `&dyn ScriptPort` arriva nel
  Task 4 (P5); il server passerà `UnavailableScripts`.
- `HEIMDALL_MIGRATIONS` (`runs.rs:481`, una versione fino a questo task). Chi le applica:
  `crates/yggdrasil-server/src/tenant_migrations.rs` (`TENANT_MIGRATIONS`, ultimo insieme, test
  `tenant_migrations_has_five_sets_heimdall_last`), `backup/mongo.rs::known_migrations`, l'harness
  di `tests/it/flows_app.rs` e i test di `heimdall/tests/runs.rs` (`migration_down_drops_indexes`,
  `ttl_index_present`). Il test unitario `migration_set_shape` conta le versioni.
- `mask_secret(text, &SecretValue) -> String` in `heimdall/src/mask.rs:14` (valore, percent-encoding,
  base64 di `basic`).

## `match` su `Step` (8 varianti prima del Task 2)

- wire: `flow.rs` (`StepIn` → `Step`, `Step::walk`).
- heimdall: `compile.rs`, `engine.rs`, `open_ends.rs`.
- telephony: `actuator.rs` (e attraverso `walk_steps` `references.rs`, `config_gen_apps.rs`).
- server: `ui_actuators.rs`; test `tests/it/tui_channel.rs`, `tests/it/tui_contract.rs`.
- UI: `pages/flow_steps.rs`, `actuators.rs`, `dynamic_routes.rs`.
- TUI: `ui/flow_steps.rs`; test `tests/it/render_actuators.rs`.

## Rete e portafoglio nel server

- `webhooks/net.rs`: `TenantResolver` (`:351`, risolve e controlla tutti gli indirizzi, niente
  rebinding), `check_addresses` (`:291`), `send_step(shared, tenant, &PreparedRequest, timeout)`
  (`:711`). `ServerScripts` (Task 7) riusa `send_step` per ogni richiesta `http` di uno script.
- `flows/http_port.rs`: `ServerHttp { shared, tenant }` (porta HTTP) e `VaultSecrets { vault, db,
  slug }` (porta dei segreti).
- `services/mod.rs:86`: `FlowSecretReferences` (attuatori e instradamenti dinamici); gli script
  si aggiungono nel Task 9.

## Controlli, TUI

- `security/check.rs:79`: `CheckInput`; testi in `yggdrasil-ui/src/security.rs:151`
  `CHECK_TEXTS: [(u8, &str, &str); 18]` (18 → 19 nel Task 7); la TUI li legge con
  `ui/security.rs::check_texts`.
- `yggdrasil-tui/src/ui/form.rs:19`: `FieldKind { Text, Password, Select, Multi }`: **nessun campo
  multilinea**; P9 (`FieldKind::Multiline { rows }`) serve davvero (Task 11).

## Scostamenti dalla §5 della spec

- `muspell` **non** dipende più da `yggdrasil-shared` (tolto nel Task 1); nessun crate usa più
  `yggdrasil-shared`, quindi il Task 2 toglie la voce di `[workspace.dependencies]` (il crate resta
  membro del workspace).
- `muspell/src/main.rs` non è più di 3 righe: è il prototipo del Task 1 (P2), con le dipendenze
  fissate (`rquickjs =0.15.0`, `landlock =0.4.8`, `seccompiler =0.5.0`).
- `yggdrasil-heimdall` non ha un binario `tests/it`: il solo `tests/runs.rs`. Il Task 2 lo sposta
  in `tests/it/runs.rs` con un `tests/it/main.rs` che registra anche `scripts.rs` (un solo
  binario per crate, Global Constraints).
- Il resto della §5 corrisponde (27 moduli, 23 concedibili, seed 17, `HEIMDALL_MIGRATIONS` 1,
  controlli 1-18, `yggdrasil-sandbox` vuoto).
