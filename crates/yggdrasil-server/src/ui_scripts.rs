//! Backend delle server function degli script (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §23), per il pannello web e la
//! TUI: guardia di rotta (`Scripts` del tenant), chi agisce, `Vault` per le
//! credenziali, viste. Arriva col Task 10 del piano; le regole staranno solo
//! in `services::scripts`.
//!
//! Nessuna server function esegue uno script né legge il valore di un
//! segreto; verso il browser vanno solo messaggi dell'elenco chiuso.
