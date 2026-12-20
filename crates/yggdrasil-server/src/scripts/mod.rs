//! Isolamento degli script nel server (Fase 5, pezzo 4a, spec
//! `2026-12-17-phase5-muspell-js-design.md` §10.5, §15, §18, ADR-0008):
//!
//! - [`sandbox`]: stato della sonda (`muspell probe`, all'avvio in
//!   background, ogni 6 ore, a ogni `check-security`);
//! - [`limiter`]: limitatore dei processi (32 per la piattaforma, 8 per
//!   tenant);
//! - `mediate`: rete degli script mediata dal server (lista esatta di host,
//!   protezione SSRF dei webhook, credenziali per riferimento, maschera di
//!   ogni eco dei segreti).
//! - [`program`]: controlli sul file dei programmi `exec` (pezzo 4b);
//! - [`exec`]: approvazioni, regole e lanciatore `muspell exec` (pezzo 4b);
//! - [`db`]: database degli script (pezzo 6), driver nel server e ogni
//!   operazione mediata dal messaggio `db` del protocollo 2.
//!
//! La porta del motore che li usa è
//! [`crate::flows::script_port::ServerScripts`].
//!
//! Fail closed: nessun percorso avvia `muspell run` o `muspell exec` se la
//! sonda non ha confermato Landlock, seccomp e `no_new_privs`; nessuna
//! chiave di configurazione, variabile d'ambiente o feature salta
//! l'isolamento.

pub mod db;
pub mod exec;
pub mod limiter;
pub(crate) mod mediate;
pub mod program;
pub mod sandbox;

use std::net::IpAddr;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use db::ScriptDbNetwork;
use limiter::ScriptLimiter;
use sandbox::SandboxState;

/// Una lista condivisa sostituita per intero: chi legge prende l'`Arc`
/// interno e lo tiene per l'operazione, chi scrive sostituisce l'`Arc`.
pub type SharedList<T> = Arc<RwLock<Arc<Vec<T>>>>;

/// Stato degli script condiviso dal servizio: isolamento, posti dei
/// processi, lista della piattaforma per i database e indirizzi del MongoDB
/// del centralino (P5 del piano dei database). Il predefinito non ha mai
/// sondato: nessuno script gira; le due liste sono vuote.
#[derive(Clone, Default)]
pub struct ScriptsShared {
    pub sandbox: SandboxState,
    pub limiter: ScriptLimiter,
    /// Indirizzi non pubblici ammessi dalla piattaforma per i database degli
    /// script (§14 della spec dei database): sostituita per intero al
    /// salvataggio, letta a ogni connessione.
    pub db_networks: SharedList<ScriptDbNetwork>,
    /// Indirizzi e porte del MongoDB del centralino, risolti (§11.5): mai
    /// raggiungibili da uno script, qualunque ammissione.
    pub own_mongo: SharedList<(IpAddr, u16)>,
    /// `own_mongo` è stato risolto almeno una volta. Finché è `false`
    /// l'insieme non è noto e si chiude per difetto: la lista della
    /// piattaforma non accetta voci e nessuna connessione di database va
    /// verso indirizzi non pubblici (`db::own_mongo::check` →
    /// `Unknown`). Si imposta con `db::own_mongo::refresh` o
    /// `db::own_mongo::set`.
    pub own_mongo_resolved: Arc<AtomicBool>,
    /// Il ponte SOCKS5 di MongoDB degli script (§11.3 della spec dei
    /// database): un ascoltatore unico su `127.0.0.1`, creato al primo uso.
    pub db_bridge: db::bridge::BridgeSlot,
}

/// Il linguaggio di `init` per uno script (pezzo 5): i due enum dicono la
/// stessa cosa, uno nel protocollo con `muspell`, l'altro nella risorsa.
#[must_use]
pub fn child_language(
    language: yggdrasil_wire::scripts::Language,
) -> yggdrasil_sandbox::proto::Language {
    use yggdrasil_sandbox::proto::Language as Child;
    use yggdrasil_wire::scripts::Language;
    match language {
        Language::Javascript => Child::Javascript,
        Language::Python => Child::Python,
    }
}
