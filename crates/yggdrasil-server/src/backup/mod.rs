//! Backup e ripristino: archivio cifrato, manifesto e chiavi, impostazioni,
//! operazioni (backup, elenco, ripristino di un tenant), pianificatore e
//! riga di comando (`yggdrasil backup` e `yggdrasil restore`).

pub mod archive;
pub mod catalog;
pub mod cli;
pub mod download;
pub mod manifest;
pub mod mongo;
pub mod ops;
pub mod schedule;
pub mod settings;
pub mod vault;
pub mod view;
