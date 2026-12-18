//! `ServerScripts`, la porta [`yggdrasil_heimdall::ports::ScriptPort`] del
//! server (Fase 5, pezzo 4a, spec `2026-12-17-phase5-muspell-js-design.md`
//! §9, §14.3, §15, ADR-0008): legge lo script al momento del passo, avvia
//! `muspell run` (un processo per passo, gruppo proprio, ucciso a ogni via
//! d'uscita), media le richieste HTTP con la protezione SSRF dei webhook e
//! le credenziali (mai leggibili dallo script), maschera ogni eco dei
//! segreti e scrive la voce `script` del registro. Arriva col Task 7 del
//! piano; fino ad allora ogni passo `script` fallisce con `sandbox`.
