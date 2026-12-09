//! Rubrica aziendale condivisa (Fase 3, pezzo 6): ricerca del nome del
//! chiamante per il dialplan ([`lookup`]) e cartella delle esportazioni della
//! TUI ([`exports`]). Le rotte stanno nella v1 (`crate::api_v1::contacts`) e,
//! per i file aperti dal pannello, in `crate::panel_files`. Spec
//! `docs/superpowers/specs/2026-12-07-phase3-contacts-design.md`.

pub mod exports;
pub mod lookup;
