//! Accesso ad AstDB per le postazioni condivise, dietro un'astrazione: in
//! produzione [`yggdrasil_ari::AstDbClient`] (ARI e il context generato
//! `ygg-astdb`), nei test un AstDB in memoria. Le operazioni sono quelle del
//! client: `get`, `put`, `del`, `tree` su famiglie `ygg/…`.

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

pub use yggdrasil_ari::AstDbError;

/// Futuro di un'operazione su AstDB.
pub type AstDbFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AstDbError>> + Send + 'a>>;

/// Operazioni su AstDB usate dalle postazioni.
pub trait AstDb: Send + Sync {
    /// Valore di `family/key`, `None` se la chiave non esiste.
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>>;
    /// Scrive `family/key` = `value`.
    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()>;
    /// Cancella `family/key`; `false` se non esisteva.
    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool>;
    /// Chiavi del primo livello sotto `family`, con i valori.
    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>>;
    /// Consegna un `UserEvent` del canale `channel` (flusso ARI) al backend
    /// che aspetta le sue risposte; `true` se era suo. Il backend in memoria
    /// non ne aspetta.
    fn deliver(
        &self,
        _channel: &str,
        _eventname: &str,
        _fields: &BTreeMap<String, String>,
    ) -> bool {
        false
    }
}

impl AstDb for yggdrasil_ari::AstDbClient {
    fn get<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, Option<String>> {
        Box::pin(yggdrasil_ari::AstDbClient::get(self, family, key))
    }

    fn put<'a>(&'a self, family: &'a str, key: &'a str, value: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(yggdrasil_ari::AstDbClient::put(self, family, key, value))
    }

    fn del<'a>(&'a self, family: &'a str, key: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(yggdrasil_ari::AstDbClient::del(self, family, key))
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(yggdrasil_ari::AstDbClient::tree(self, family))
    }

    fn deliver(&self, channel: &str, eventname: &str, fields: &BTreeMap<String, String>) -> bool {
        yggdrasil_ari::AstDbClient::deliver(self, channel, eventname, fields)
    }
}

/// Chiave orfana vista da un riallineamento: slug del tenant, famiglia,
/// chiave e valore.
pub(crate) type Orphan = (String, String, String, String);

/// Stato condiviso delle postazioni: il backend di AstDB (`None` in
/// modalità setup e nei test senza Asterisk: le operazioni che devono
/// toccare AstDB rispondono che Asterisk non è raggiungibile), il lucchetto
/// che serializza le operazioni su AstDB e le chiavi orfane viste
/// dall'ultimo riallineamento. `Clone` condivide tutto.
#[derive(Clone, Default)]
pub struct HotDesk {
    pub backend: Option<Arc<dyn AstDb>>,
    pub lock: Arc<tokio::sync::Mutex<()>>,
    /// Chiavi orfane (`slug`, famiglia, chiave, valore) viste dall'ultimo
    /// riallineamento di ogni tenant: si cancellano solo se lo sono ancora
    /// al riallineamento seguente.
    pub(crate) orphans: Arc<Mutex<HashSet<Orphan>>>,
}

impl HotDesk {
    pub fn new(backend: Option<Arc<dyn AstDb>>) -> Self {
        Self {
            backend,
            ..Self::default()
        }
    }

    /// Chiavi orfane ricordate in attesa della conferma (diagnostica e test).
    pub fn remembered_orphans(&self) -> usize {
        self.orphans.lock().map_or(0, |seen| seen.len())
    }
}
