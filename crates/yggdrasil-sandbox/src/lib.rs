//! Isolamento degli script (Fase 5, pezzo 4a, ADR-0008).
//!
//! - [`proto`] e [`frame`]: protocollo fra il server e `muspell` (§9 della
//!   spec), senza dipendenze pesanti.
//! - [`profile`]: profilo seccomp `run` come dati, provato in unità (§10.3);
//!   profilo `exec` (lista negata di P12, `clone3` → `ENOSYS`) e regole
//!   Landlock `exec` calcolate in modo puro (pezzo 4b, P13).
//! - `apply` (feature `apply`, usata da `muspell`): `prctl`, `rlimit`,
//!   Landlock e seccomp applicati al processo corrente (§10.2); per il
//!   lanciatore `muspell exec` `rlimit`, Landlock e i due filtri `exec`.
//! - `client` (feature `client`, usata dal server): avvio di `muspell`,
//!   cornici asincrone, uccisione del gruppo (§9.1); raccolta delle uscite
//!   grezze di un programma `exec` con tetto e scadenza.
//!
//! Nessuna feature, chiave o variabile salta l'isolamento (§31.1): se
//! Landlock o seccomp mancano, `apply` restituisce un errore e lo script non
//! gira.

#[cfg(not(target_arch = "x86_64"))]
compile_error!("yggdrasil-sandbox supporta solo x86_64 (profilo seccomp e AUDIT_ARCH)");

pub mod frame;
pub mod profile;
pub mod proto;

#[cfg(feature = "apply")]
pub mod apply;
#[cfg(feature = "client")]
pub mod client;
