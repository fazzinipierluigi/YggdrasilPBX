//! Registro chiamate (CDR): il collettore ricostruisce le chiamate concluse
//! dagli eventi ARI ([`collector`]) e lo scrittore li salva nel database del
//! tenant ([`writer`]).

pub mod collector;
pub mod rest;
pub mod writer;
