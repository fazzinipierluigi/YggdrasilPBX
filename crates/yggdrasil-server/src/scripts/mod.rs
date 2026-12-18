//! Isolamento degli script nel server (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §10.5, §18, ADR-0008): stato
//! della sonda (`muspell probe`, all'avvio in background, ogni 6 ore, a ogni
//! `check-security` e dopo un aggiornamento) e limitatore dei processi
//! (32 per la piattaforma, 8 per tenant). Arrivano col Task 7 del piano.
//!
//! Fail closed: nessun percorso avvia `muspell run` se la sonda non ha
//! confermato Landlock, seccomp e `no_new_privs`; nessuna chiave di
//! configurazione, variabile d'ambiente o feature salta l'isolamento.
