//! Approvazioni delle richieste `exec` degli script (Fase 5, pezzo 4b, spec
//! `2026-12-17-phase5-muspell-js-design.md` §16.3, piano P9-P10): il servizio
//! della sessione della piattaforma che elenca i record di
//! `script_exec_approvals`, ne mostra il dettaglio con il codice dello
//! script e i controlli sul file, e li porta a `approved`, `refused`,
//! `revoked`. Il tenant non scrive mai in questa collezione.
//!
//! Il corpo arriva nei Task 5 e 7: qui c'è solo il posto del modulo.
