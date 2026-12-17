//! Applicazione Stasis `yggdrasil-heimdall`: la sessione di un attuatore
//! (ADR-0007, spec `2026-12-17-phase5-engine-actuators-design.md`, §7).
//! Riceve le chiamate dal dialplan generato (`Stasis(yggdrasil-heimdall,
//! actuator,{slug},{id})`), esegue i passi con il motore di
//! `yggdrasil-heimdall` e rimette il canale nel dialplan con `continue`.
//!
//! Il corpo arriva con il Task 6 del piano
//! `2026-12-17-phase5-engine-actuators.md`.
