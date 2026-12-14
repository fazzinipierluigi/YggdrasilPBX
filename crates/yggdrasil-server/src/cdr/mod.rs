//! Registro chiamate (CDR): il collettore ricostruisce le chiamate concluse
//! dagli eventi ARI ([`collector`]) e lo scrittore li salva nel database del
//! tenant ([`writer`]). Ricerca ed esportazione stanno in
//! `services::cdr`, servite dalla v1 (`api_v1::cdr`) e dalla rotta interna
//! del pannello (`panel_files`).

pub mod collector;
pub mod numbers;
pub mod writer;
