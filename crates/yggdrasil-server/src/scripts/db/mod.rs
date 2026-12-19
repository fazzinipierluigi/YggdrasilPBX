//! Database degli script (Fase 5, pezzo 6, spec
//! `2026-12-19-phase5-db-design.md`, ADR-0008 addendum «Pezzo 6»).
//!
//! I driver girano nel server: `muspell` non apre connessioni, chiede ogni
//! operazione con un messaggio `db` del protocollo 2 e il server la media
//! (permesso dello script, stringa di connessione dal portafoglio, indirizzi
//! controllati una volta, TLS verso i pubblici, audit delle scritture prima
//! di eseguirle, limiti di righe, byte, tempo e connessioni). La stringa di
//! connessione, l'utente e la password non arrivano mai allo script, al
//! registro, all'audit né al log.
//!
//! Qui la forma della lista della piattaforma ([`ScriptDbNetwork`]), il
//! parser delle stringhe di connessione ([`uri`]), gli indirizzi del
//! MongoDB del centralino ([`own_mongo`]) e la connessione controllata
//! ([`connect`]); gli altri moduli arrivano con i task seguenti del piano
//! (`bridge`, `pg`, `mysql`, `mssql`, `mongo`, `value`, `audit`, P4).

pub mod connect;
pub mod own_mongo;
pub mod uri;

use serde::{Deserialize, Serialize};
use yggdrasil_telephony::security::Cidr;

/// Una voce della lista della piattaforma per i database degli script
/// (§14.1): `network` tutto interno, tutto nel loopback o tutto nel
/// link-local, con 1-10 porte obbligatorie; `tenants` `None` per tutti. In
/// `platform_config` come nella §14.1 (`tenants: null` per tutti).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptDbNetwork {
    pub network: Cidr,
    pub ports: Vec<u16>,
    pub tenants: Option<Vec<String>>,
}
