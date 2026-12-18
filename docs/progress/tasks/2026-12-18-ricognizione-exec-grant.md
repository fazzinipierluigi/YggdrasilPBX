# Ricognizione per l'`ExecGrant` (Fase 5, pezzo 4b, Task 1, Step 1)

Data: 2026-12-18. Spec: `docs/superpowers/specs/2026-12-17-phase5-muspell-js-design.md` (§16).
Ricerche strutturali con `codebase-memory-mcp` (progetto `home-gigi-Scrivania-Projects-YggdrasilPBX`),
letterali con grep.

## Server: corsa degli script

- `flows/script_port.rs`: `ServerScripts` (`run`, `execute`, `attempt`, `exit_failure`, `warn`) e
  `converse` (righe 391-550) che costruisce `Init` (con `exec_grants: Vec::new()`) e gestisce i
  messaggi del figlio; `ChildMsg::Exec` oggi riceve un errore `not_granted` (riga 498). Il Task 6
  sostituisce quel ramo.
- `flows/session.rs` costruisce `ServerScripts` (riga 313) con `ScriptsShared`.
- Altri costruttori di `Init`: `services/scripts.rs` (verifica sintassi, riga 516) e
  `scripts/sandbox.rs` (sonda, riga 290): ricevono `exec: None`.
- `services/scripts.rs`: `validate_draft` (riga 347) rifiuta oggi ogni `exec` non vuoto (422); il Task 7
  lo cambia con le regole di `heimdall::exec_rules`.
- `security/check.rs`: `gather_scripts` (riga 1406) alimenta il controllo 19 (Task 6).

## Migrazioni e backup

- `known_migrations` (`backup/mongo.rs`) elenca 8 insiemi; con `SANDBOX_MIGRATIONS` diventano 9.
- `main.rs` applica `SECURITY_MIGRATIONS` e `FIRMWARE_MIGRATIONS` al database di controllo, uscita 1
  su errore: `SANDBOX_MIGRATIONS` segue lo stesso schema, dopo `SECURITY_MIGRATIONS`.
- `backup/catalog.rs`: `CONTROL_INCLUDED` (4 voci) riceve `script_exec_approvals`.
- Il modello degli indici (`create_index`/`drop_index` con codici 26 e 27 tollerati) sta in
  `heimdall/src/runs.rs` (`indexes_up`/`indexes_down`).

## Audit

- `services/audit.rs`: `SCRIPT_CREATE`/`UPDATE`/`DELETE`; si aggiunge `SCRIPT_EXEC_REQUEST`.
- `services/platform_audit.rs`: azioni senza prefisso `platform.` (P2).

## Contratti

- `yggdrasil-sandbox::proto`: `Init`, `ExecResponse`, `ErrorKind` (nessun costruttore di
  `ExecResponse` fuori dai test). `Mode::Exec` esiste già.
- `yggdrasil-wire::scripts`: `ExecGrant`, `GrantStatus` (4 stati del tenant), `ExecGrantView`.
- `heimdall::runs::ScriptExecRecord` ha un solo costruttore (test `step_record_script_defaults_none`).
- Rotte e pannello: `api_v1/mod.rs` unisce `ROUTES` e `Doc`; la TUI ha le operazioni della
  piattaforma in `crates/yggdrasil-tui/src/protocol.rs`, il pannello `platform_nav` in
  `crates/yggdrasil-ui/src/layout.rs` (Task 8 e 9, non toccati qui).
