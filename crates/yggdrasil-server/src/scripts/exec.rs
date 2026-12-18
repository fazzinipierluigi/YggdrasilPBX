//! Esecuzione di un programma approvato dal server (Fase 5, pezzo 4b, spec
//! §16.4-§16.5, piano P5, P14-P16): avvio di `muspell exec` con i file
//! controllati (`dev` e `ino`), raccolta delle uscite con i tetti di 64 KiB e
//! 16 KiB, uccisione del gruppo del lanciatore a ogni via d'uscita.
//!
//! Mai nel log, nell'audit o nel registro: argomenti, `stdin`, `stdout`,
//! `stderr` del programma. Il corpo arriva nel Task 6.
