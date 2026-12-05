//! Provisioning dei telefoni lato server: la rotta pubblica
//! `/_prov/{token}/{file}` ([`http`]), l'indice dei token dei tenant
//! ([`index`]), i limiti per IP ([`guard`]) e il profilo del telefono per i
//! generatori ([`profile`]).

pub mod guard;
pub mod http;
pub mod index;
pub mod profile;
pub mod rest;

pub use guard::{Guard, RateLimiter, UnknownMacs};
pub use http::{PROV_ROUTE, plain_app, router};
pub use index::{IndexEntry, TokenIndex, rebuild_index, refresh_tenant, run_index_refresh};
pub use profile::{BuiltProfile, KeysOrigin, SIP_PORT, build_profile};

use std::sync::{Arc, Mutex, RwLock};
use yggdrasil_telephony::provisioning::PlatformProvisioning;

/// Stato condiviso del provisioning, dentro `AppState`.
#[derive(Clone, Default)]
pub struct ProvisioningShared {
    /// Token attuali e precedenti di tutti i tenant, per hash.
    pub index: Arc<RwLock<TokenIndex>>,
    /// Impostazioni di piattaforma (URL pubblico, host SIP, HTTP in chiaro).
    pub platform: Arc<RwLock<PlatformProvisioning>>,
    /// Limitatore e contatore dei MAC sconosciuti: un `std::sync::Mutex`
    /// tenuto sempre senza `await`.
    pub guard: Arc<Mutex<Guard>>,
    /// Serializza chi rilegge MongoDB e poi scrive in memoria
    /// ([`rebuild_index`], [`refresh_tenant`] e il salvataggio delle
    /// impostazioni di piattaforma): tenuto dalla lettura alla scrittura, ogni
    /// scrittore pubblica dati letti dopo che il precedente ha finito. Senza,
    /// una ricostruzione periodica partita prima di una rotazione (o del
    /// salvataggio che spegne l'HTTP in chiaro) la annullerebbe fino a 60 s.
    pub refresh_lock: Arc<tokio::sync::Mutex<()>>,
}

impl ProvisioningShared {
    /// Copia delle impostazioni di piattaforma.
    pub fn platform(&self) -> PlatformProvisioning {
        match self.platform.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Sostituisce le impostazioni di piattaforma.
    pub fn set_platform(&self, platform: PlatformProvisioning) {
        match self.platform.write() {
            Ok(mut guard) => *guard = platform,
            Err(poisoned) => *poisoned.into_inner() = platform,
        }
    }

    /// Esegue `f` con il limitatore e il contatore, senza mai attendere.
    pub(crate) fn with_guard<T>(&self, f: impl FnOnce(&mut Guard) -> T) -> T {
        match self.guard.lock() {
            Ok(mut guard) => f(&mut guard),
            Err(poisoned) => f(&mut poisoned.into_inner()),
        }
    }

    /// Esegue `f` sull'indice in lettura.
    pub(crate) fn read_index<T>(&self, f: impl FnOnce(&TokenIndex) -> T) -> T {
        match self.index.read() {
            Ok(guard) => f(&guard),
            Err(poisoned) => f(&poisoned.into_inner()),
        }
    }

    /// Esegue `f` sull'indice in scrittura.
    pub(crate) fn write_index<T>(&self, f: impl FnOnce(&mut TokenIndex) -> T) -> T {
        match self.index.write() {
            Ok(mut guard) => f(&mut guard),
            Err(poisoned) => f(&mut poisoned.into_inner()),
        }
    }
}
