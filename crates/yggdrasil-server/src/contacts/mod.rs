//! Rubrica aziendale condivisa (Fase 3, pezzo 6): REST del tenant
//! ([`rest`]), ricerca del nome del chiamante per il dialplan ([`lookup`]) e
//! cartella delle esportazioni della TUI ([`exports`]). Spec
//! `docs/superpowers/specs/2026-12-07-phase3-contacts-design.md`.

pub mod exports;
pub mod lookup;
pub mod rest;
