//! Provisioning dei telefoni lato server: la rotta pubblica
//! `/_prov/{token}/{file}` ([`http`]), l'indice dei token dei tenant
//! ([`index`]), i limiti per IP ([`guard`]) e il profilo del telefono per i
//! generatori ([`profile`]), il rendering dei file personalizzati in un
//! processo figlio ([`render`]), i file della libreria dei firmware
//! ([`firmware_files`]) e la directory per i telefoni ([`directory`]).

pub mod directory;
pub mod fetch;
pub mod firmware_files;
pub mod guard;
pub mod http;
pub mod index;
pub mod profile;
pub mod render;
pub mod rest;

pub use directory::PhoneBucket;
pub use guard::{Guard, RateLimiter, UnknownMacs};
pub use http::{DIR_ROUTE, PROV_ROUTE, plain_app, router};
pub use index::{IndexEntry, TokenIndex, rebuild_index, refresh_tenant, run_index_refresh};
pub use profile::{BuiltProfile, KeysOrigin, SIP_PORT, build_profile};

use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use yggdrasil_telephony::provisioning::PlatformProvisioning;
use yggdrasil_telephony::provisioning::directory::BUILD_PERMITS;

/// Cartella della libreria dei firmware.
pub const FIRMWARE_DIR: &str = "/var/lib/yggdrasil/firmware";
/// Rendering dei file personalizzati insieme, al massimo.
pub const MAX_RENDERS: usize = 4;

/// Limiti della libreria dei firmware (spec §9.1, §9.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirmwareLimits {
    /// Byte di un file, al massimo.
    pub max_file: u64,
    /// Byte di tutta la libreria, al massimo.
    pub max_library: u64,
    /// Byte liberi che devono restare sul disco dopo un caricamento.
    pub min_free: u64,
    /// Scaricamenti di firmware insieme, al massimo (oltre: 503).
    pub max_downloads: usize,
}

impl Default for FirmwareLimits {
    fn default() -> Self {
        Self {
            max_file: 512 * 1024 * 1024,
            max_library: 8 * 1024 * 1024 * 1024,
            min_free: 1024 * 1024 * 1024,
            max_downloads: 16,
        }
    }
}

/// Stato condiviso del provisioning, dentro `AppState`.
#[derive(Clone)]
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
    /// Cartella della libreria dei firmware ([`FIRMWARE_DIR`]; nei test una
    /// cartella temporanea).
    pub firmware_dir: PathBuf,
    pub firmware_limits: FirmwareLimits,
    /// Spazio libero da usare al posto di quello misurato nella cartella dei
    /// firmware (solo per le prove).
    pub free_space_override: Option<u64>,
    /// Scaricamenti di firmware in corso (`firmware_limits.max_downloads`
    /// permessi; il permesso resta nel corpo fino alla fine).
    pub downloads: Arc<tokio::sync::Semaphore>,
    /// Un caricamento di firmware alla volta.
    pub upload_lock: Arc<tokio::sync::Mutex<()>>,
    /// Rendering dei file personalizzati insieme ([`MAX_RENDERS`] permessi).
    pub renders: Arc<tokio::sync::Semaphore>,
    /// Binario del processo figlio `render-template`; `None`:
    /// `/proc/self/exe`, valido anche dopo un aggiornamento sul posto (nei
    /// test `env!("CARGO_BIN_EXE_yggdrasil")`).
    pub render_binary: Option<PathBuf>,
    /// Costruzioni di directory insieme ([`BUILD_PERMITS`] permessi, pezzo 8).
    pub directory_builds: Arc<tokio::sync::Semaphore>,
    /// Richieste di directory per telefono (`std::sync::Mutex`, mai tenuto
    /// attraverso un `await`).
    pub directory_bucket: Arc<Mutex<PhoneBucket>>,
}

impl Default for ProvisioningShared {
    fn default() -> Self {
        let firmware_limits = FirmwareLimits::default();
        Self {
            index: Arc::default(),
            platform: Arc::default(),
            guard: Arc::default(),
            refresh_lock: Arc::default(),
            firmware_dir: PathBuf::from(FIRMWARE_DIR),
            firmware_limits,
            free_space_override: None,
            downloads: Arc::new(tokio::sync::Semaphore::new(firmware_limits.max_downloads)),
            upload_lock: Arc::default(),
            renders: Arc::new(tokio::sync::Semaphore::new(MAX_RENDERS)),
            render_binary: None,
            directory_builds: Arc::new(tokio::sync::Semaphore::new(BUILD_PERMITS)),
            directory_bucket: Arc::default(),
        }
    }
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
