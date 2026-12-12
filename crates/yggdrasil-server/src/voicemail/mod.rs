//! Caselle vocali native (Fase 2, pezzo 5): lettura e gestione dello spool
//! di `app_voicemail` e avvisi email dei messaggi nuovi. Le rotte stanno
//! nella v1 (`api_v1::voicemail`); ascolto e download dei messaggi dal
//! pannello in `panel_files`.

pub mod mailer;
pub mod notify;
pub mod spool;
