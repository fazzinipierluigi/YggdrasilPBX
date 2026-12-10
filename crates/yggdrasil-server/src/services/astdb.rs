//! Accesso ad AstDB per le postazioni condivise, dietro un'astrazione: in
//! produzione [`yggdrasil_ari::AstDbClient`] (ARI e il context generato
//! `ygg-astdb`), nei test un AstDB in memoria. Le operazioni sono quelle del
//! client: `get`, `put`, `del`, `tree` su famiglie `ygg/…`.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

pub use yggdrasil_ari::{AstDbError, DndOp, DndReply, QueueMemberState, QueueOp, QueueState};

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
    /// Cancella `family/key` solo se vale ancora `expected`; `false` se
    /// manca o vale altro.
    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        expected: &'a str,
    ) -> AstDbFuture<'a, bool>;
    /// Chiavi del primo livello sotto `family`, con i valori.
    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>>;
    /// Azione su un operatore via `ygg-queue`, con l'esito di Asterisk. Un
    /// backend senza code risponde `Failed`.
    fn queue_op<'a>(
        &'a self,
        _op: QueueOp,
        _slug: &'a str,
        _queue: &'a str,
        _extension: &'a str,
    ) -> AstDbFuture<'a, String> {
        Box::pin(async { Err(AstDbError::Failed) })
    }
    /// Membri e attese della coda via `ygg-queue`.
    fn queue_read<'a>(&'a self, _slug: &'a str, _queue: &'a str) -> AstDbFuture<'a, QueueState> {
        Box::pin(async { Err(AstDbError::Failed) })
    }
    /// Attiva o disattiva il follow-me via `ygg-followme`.
    fn follow_me<'a>(
        &'a self,
        _slug: &'a str,
        _extension: &'a str,
        _active: bool,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(async { Err(AstDbError::Failed) })
    }
    /// Scrive `1` solo se la chiave del follow-me manca, nella stessa
    /// esecuzione del dialplan; restituisce lo stato che resta in AstDB.
    fn follow_me_seed<'a>(&'a self, _slug: &'a str, _extension: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(async { Err(AstDbError::Failed) })
    }
    /// Operazione sul non disturbare dell'interno via `ygg-dnd`, con
    /// l'origine del cambio (`api`, `panel`, `tui`, `sync`). Un backend
    /// senza non disturbare risponde `Failed`.
    fn dnd<'a>(
        &'a self,
        _slug: &'a str,
        _extension: &'a str,
        _op: DndOp,
        _source: &'a str,
    ) -> AstDbFuture<'a, DndReply> {
        Box::pin(async { Err(AstDbError::Failed) })
    }
    /// Riallinea la spia della postazione al non disturbare di chi la
    /// occupa, via `ygg-dnd`.
    fn dnd_desk<'a>(&'a self, _slug: &'a str, _desk: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(async { Err(AstDbError::Failed) })
    }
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

    fn del_if<'a>(
        &'a self,
        family: &'a str,
        key: &'a str,
        expected: &'a str,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(yggdrasil_ari::AstDbClient::del_if(
            self, family, key, expected,
        ))
    }

    fn tree<'a>(&'a self, family: &'a str) -> AstDbFuture<'a, Vec<(String, String)>> {
        Box::pin(yggdrasil_ari::AstDbClient::tree(self, family))
    }

    fn queue_op<'a>(
        &'a self,
        op: QueueOp,
        slug: &'a str,
        queue: &'a str,
        extension: &'a str,
    ) -> AstDbFuture<'a, String> {
        Box::pin(yggdrasil_ari::AstDbClient::queue_op(
            self, op, slug, queue, extension,
        ))
    }

    fn queue_read<'a>(&'a self, slug: &'a str, queue: &'a str) -> AstDbFuture<'a, QueueState> {
        Box::pin(yggdrasil_ari::AstDbClient::queue_read(self, slug, queue))
    }

    fn follow_me<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        active: bool,
    ) -> AstDbFuture<'a, bool> {
        Box::pin(yggdrasil_ari::AstDbClient::follow_me(
            self, slug, extension, active,
        ))
    }

    fn follow_me_seed<'a>(&'a self, slug: &'a str, extension: &'a str) -> AstDbFuture<'a, bool> {
        Box::pin(yggdrasil_ari::AstDbClient::follow_me_seed(
            self, slug, extension,
        ))
    }

    fn dnd<'a>(
        &'a self,
        slug: &'a str,
        extension: &'a str,
        op: DndOp,
        source: &'a str,
    ) -> AstDbFuture<'a, DndReply> {
        Box::pin(yggdrasil_ari::AstDbClient::dnd(
            self, slug, extension, op, source,
        ))
    }

    fn dnd_desk<'a>(&'a self, slug: &'a str, desk: &'a str) -> AstDbFuture<'a, ()> {
        Box::pin(yggdrasil_ari::AstDbClient::dnd_desk(self, slug, desk))
    }

    fn deliver(&self, channel: &str, eventname: &str, fields: &BTreeMap<String, String>) -> bool {
        yggdrasil_ari::AstDbClient::deliver(self, channel, eventname, fields)
    }
}

/// Chiave orfana vista da un riallineamento: slug del tenant, famiglia,
/// chiave e valore.
pub(crate) type Orphan = (String, String, String, String);

/// Età minima di una chiave orfana prima di cancellarla: deve essere stata
/// vista orfana, con lo stesso valore, in riallineamenti distanti almeno
/// tanto. I tentativi ravvicinati dopo una connessione ad ARI non bastano.
pub const ORPHAN_MIN_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// Stato condiviso delle postazioni: il backend di AstDB (`None` in
/// modalità setup e nei test senza Asterisk: le operazioni che devono
/// toccare AstDB rispondono che Asterisk non è raggiungibile), il lucchetto
/// che serializza le operazioni su AstDB e le chiavi orfane viste
/// dall'ultimo riallineamento. `Clone` condivide tutto.
#[derive(Clone)]
pub struct HotDesk {
    pub backend: Option<Arc<dyn AstDb>>,
    pub lock: Arc<tokio::sync::Mutex<()>>,
    /// Chiavi orfane (`slug`, famiglia, chiave, valore) viste dall'ultimo
    /// riallineamento di ogni tenant, con l'istante della prima volta: si
    /// cancellano solo se lo sono ancora a un riallineamento seguente, ad
    /// almeno `orphan_min_age` di distanza.
    pub(crate) orphans: Arc<Mutex<HashMap<Orphan, std::time::Instant>>>,
    /// Vedi [`ORPHAN_MIN_AGE`].
    pub orphan_min_age: std::time::Duration,
    /// Chiede un allineamento di follow-me e operatori fra AstDB e MongoDB
    /// (vedi `queue_agents::run_state_sync`): a ogni generazione e a ogni
    /// connessione ad ARI.
    pub state_sync: Arc<tokio::sync::Notify>,
    /// Presenza: lucchetti per tenant delle scritture del non disturbare,
    /// copia e chiavi orfane (vedi `services::presence`).
    pub presence: super::presence::PresenceShared,
}

impl Default for HotDesk {
    fn default() -> Self {
        Self {
            backend: None,
            lock: Arc::default(),
            orphans: Arc::default(),
            orphan_min_age: ORPHAN_MIN_AGE,
            state_sync: Arc::default(),
            presence: Default::default(),
        }
    }
}

impl HotDesk {
    pub fn new(backend: Option<Arc<dyn AstDb>>) -> Self {
        Self {
            backend,
            ..Self::default()
        }
    }

    /// Età minima degli orfani diversa da [`ORPHAN_MIN_AGE`] (nei test).
    pub fn with_orphan_min_age(mut self, age: std::time::Duration) -> Self {
        self.orphan_min_age = age;
        self
    }

    /// Chiavi orfane ricordate in attesa della conferma (diagnostica e test).
    pub fn remembered_orphans(&self) -> usize {
        self.orphans.lock().map_or(0, |seen| seen.len())
    }
}
