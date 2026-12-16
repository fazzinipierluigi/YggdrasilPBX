//! Backend delle server function del portafoglio credenziali
//! (`yggdrasil_ui::server::vault`, Fase 5, pezzo 1), per il pannello web e la
//! TUI. Le server function e le regole arrivano con i Task successivi: le
//! regole stanno solo in `services::vault`, qui la guardia di rotta
//! (`Vault` del tenant), chi agisce e le viste.
//!
//! Il valore di un segreto non torna mai al browser dopo la scrittura:
//! nessuna server function chiama `Vault::resolve`.
