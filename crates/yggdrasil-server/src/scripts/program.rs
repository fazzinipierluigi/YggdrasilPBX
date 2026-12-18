//! Controlli sul file del programma di una richiesta `exec` (Fase 5, pezzo
//! 4b, spec §16.3 e §16.4, piano P3-P6, P22): `realpath` nelle cartelle
//! ammesse, file regolare, proprietario root, nessuna scrittura per gruppo
//! o altri, antenati di root, formato (ELF a 64 bit o script con `#!`),
//! interprete, caricatore e `read_paths`; le impronte si calcolano solo
//! all'approvazione.
//!
//! Decisione dell'utente (§16.6): l'impronta del file **non** ferma
//! l'esecuzione; un file sparito o non conforme fa fallire la corsa con
//! `exec_missing`. Il corpo arriva nel Task 5.
