//! Backup e ripristino: archivio cifrato, manifesto e chiavi, impostazioni,
//! operazioni (backup, elenco, ripristino di un tenant) e pianificatore.

pub mod archive;
pub mod catalog;
pub mod manifest;
pub mod mongo;
pub mod ops;
pub mod rest;
pub mod schedule;
pub mod settings;
