//! Accesso ad AstDB via ARI e dialplan, senza AMI né `live_dangerously`.
//!
//! Ogni operazione crea con `POST /ari/channels` un canale
//! `Local/answer@ygg-astdb`: la parte `;2` risponde e aspetta, la parte `;1`
//! esegue `run@ygg-astdb` con le variabili di canale della richiesta
//! (`YGG_REQ`, `YGG_OP`, `YGG_FAMILY`, `YGG_KEY`, `YGG_VALUE`). Il context
//! `ygg-astdb` (generato da `yggdrasil-telephony`, fuori da ogni
//! `tenant-…` e mai incluso dagli endpoint) forza le chiavi sotto `ygg/`, le
//! filtra con `FILTER` ed esegue `DB()`, `DB_DELETE()` o `DB_KEYS()`; nel
//! dialplan queste funzioni non sono "pericolose". L'esito torna con
//! `UserEvent(YggAstDb,req: …,status: …)` sul flusso degli eventi ARI, che
//! chi lo legge consegna con [`AstDbClient::deliver`]; `tree` manda un
//! evento `status: item` per chiave e poi `status: ok` con il conteggio.
//!
//! I valori sono controllati prima di creare il canale con lo stesso
//! insieme di caratteri del filtro del dialplan: un valore che il filtro
//! cambierebbe (e che quindi toccherebbe un'altra chiave) è rifiutato qui.
//! Verifica su Asterisk 22.11 del 2026-11-08: vedi
//! `docs/superpowers/specs/2026-11-01-phase2-extensions-design.md`.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::{AriClient, AriError};

/// Context generato che esegue le operazioni su AstDB.
pub const ASTDB_CONTEXT: &str = "ygg-astdb";
/// Nome dell'evento di risposta del context.
pub const ASTDB_EVENT: &str = "YggAstDb";
/// Endpoint del canale creato per ogni operazione.
const ENDPOINT: &str = "Local/answer@ygg-astdb";
/// Estensione eseguita dalla parte `;1` del canale.
const RUN: &str = "run";
/// Tempo massimo di un'operazione intera: creazione del canale e
/// `UserEvent` di risposta (tutti gli eventi, per `tree`). In loopback la
/// risposta arriva in millisecondi.
pub const ASTDB_TIMEOUT: Duration = Duration::from_secs(3);
/// Chiavi massime di `tree`: lo stesso limite del ciclo nel dialplan. Il
/// dialplan ha anche un limite di lunghezza: l'elenco di `DB_KEYS` (chiavi
/// separate da virgole) sotto i 4000 caratteri, perché `Set` tronca in
/// silenzio a 4095 (VAR_BUF_SIZE). Con chiavi di 4 cifre il limite reale è
/// quindi circa 800 chiavi (790 verificate su Asterisk 22.11, 900 rifiutate
/// con `reason: size`).
const MAX_TREE: usize = 1000;

#[derive(Debug, thiserror::Error)]
pub enum AstDbError {
    #[error("ARI non raggiungibile per AstDB: {0}")]
    Ari(#[from] AriError),

    #[error("nessuna risposta da Asterisk per AstDB")]
    Timeout,

    #[error("Asterisk ha rifiutato l'operazione su AstDB")]
    Failed,

    #[error("valore non ammesso per AstDB: {0}")]
    InvalidInput(&'static str),

    #[error("risposta di AstDB non valida: {0}")]
    Protocol(String),

    #[error("troppe chiavi in {family}: oltre 1000, o elenco da 4000 caratteri in su")]
    TooLarge { family: String },

    #[error(
        "chiave non valida in {family} (filtrata: «{near}»): va cancellata a mano in Asterisk (database del)"
    )]
    InvalidKey { family: String, near: String },
}

/// `true` per i canali creati da [`AstDbClient`]
/// (`Local/answer@ygg-astdb-0000000a;1`): non sono chiamate, e registro
/// chiamate e chiamate attive li ignorano.
pub fn is_astdb_channel(name: &str) -> bool {
    name.strip_prefix("Local/")
        .and_then(|rest| rest.split_once('@'))
        .and_then(|(_, rest)| rest.strip_prefix(ASTDB_CONTEXT))
        .is_some_and(|rest| rest.starts_with('-'))
}

/// Caratteri di chiavi e valori: quelli del filtro del dialplan.
fn is_value_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Famiglia `ygg/…`: segmenti non vuoti di caratteri ammessi. Restituisce
/// la parte dopo `ygg/`, che il dialplan rimette sotto `ygg/`.
fn relative_family(family: &str) -> Result<&str, AstDbError> {
    let rest = family
        .strip_prefix("ygg/")
        .ok_or(AstDbError::InvalidInput("famiglia fuori da ygg/"))?;
    if rest.is_empty()
        || rest
            .split('/')
            .any(|segment| segment.is_empty() || !segment.chars().all(is_value_char))
    {
        return Err(AstDbError::InvalidInput("famiglia"));
    }
    Ok(rest)
}

fn check_key(key: &str) -> Result<(), AstDbError> {
    if key.is_empty() || !key.chars().all(is_value_char) {
        return Err(AstDbError::InvalidInput("chiave"));
    }
    Ok(())
}

fn check_value(value: &str) -> Result<(), AstDbError> {
    if !value.chars().all(is_value_char) {
        return Err(AstDbError::InvalidInput("valore"));
    }
    Ok(())
}

type Pending = Arc<Mutex<HashMap<String, UnboundedSender<BTreeMap<String, String>>>>>;

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

/// Identificativo di richiesta, solo lettere e cifre (passa intatto dal
/// filtro del dialplan): contatore e istante, distinto anche fra riavvii.
fn request_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("r{}t{nanos}", NEXT_REQUEST.fetch_add(1, Ordering::Relaxed))
}

/// Toglie la richiesta dalle attese anche se l'operazione si interrompe.
struct Waiting {
    pending: Pending,
    id: String,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(&self.id);
        }
    }
}

/// Client di AstDB via ARI. Le risposte arrivano dal flusso degli eventi:
/// chi lo legge chiama [`AstDbClient::deliver`] per ogni `ChannelUserevent`.
#[derive(Clone)]
pub struct AstDbClient {
    ari: AriClient,
    pending: Pending,
    timeout: Duration,
}

impl AstDbClient {
    pub fn new(ari: AriClient) -> Self {
        Self {
            ari,
            pending: Arc::new(Mutex::new(HashMap::new())),
            timeout: ASTDB_TIMEOUT,
        }
    }

    /// Richieste in attesa di risposta (diagnostica e test): dopo un esito,
    /// anche un timeout, la richiesta non c'è più.
    pub fn pending_requests(&self) -> usize {
        self.pending.lock().map_or(0, |pending| pending.len())
    }

    /// Tempo massimo di un'operazione (predefinito [`ASTDB_TIMEOUT`]).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Consegna un `UserEvent` del canale `channel` alla richiesta che lo
    /// aspetta; `true` se era una risposta attesa. Non blocca.
    pub fn deliver(
        &self,
        channel: &str,
        eventname: &str,
        fields: &BTreeMap<String, String>,
    ) -> bool {
        // Solo dai canali creati da questo client: un `UserEvent` uguale da
        // un altro canale (un dialplan qualsiasi) non è una risposta.
        if eventname != ASTDB_EVENT || !is_astdb_channel(channel) {
            return false;
        }
        let Some(id) = fields.get("req") else {
            return false;
        };
        let Ok(pending) = self.pending.lock() else {
            return false;
        };
        pending
            .get(id)
            .is_some_and(|sender| sender.send(fields.clone()).is_ok())
    }

    /// Valore di `family/key`, `None` se la chiave non esiste.
    pub async fn get(&self, family: &str, key: &str) -> Result<Option<String>, AstDbError> {
        let family = relative_family(family)?;
        check_key(key)?;
        let reply = self.single("get", family, key, "").await?;
        match reply.get("found").map(String::as_str) {
            Some("1") => Ok(Some(reply.get("value").cloned().unwrap_or_default())),
            Some("0") => Ok(None),
            _ => Err(AstDbError::Protocol("get senza found".into())),
        }
    }

    /// Scrive `family/key` = `value`.
    pub async fn put(&self, family: &str, key: &str, value: &str) -> Result<(), AstDbError> {
        let family = relative_family(family)?;
        check_key(key)?;
        check_value(value)?;
        self.single("put", family, key, value).await.map(|_| ())
    }

    /// Cancella `family/key`; `false` se la chiave non esisteva.
    pub async fn del(&self, family: &str, key: &str) -> Result<bool, AstDbError> {
        let family = relative_family(family)?;
        check_key(key)?;
        let reply = self.single("del", family, key, "").await?;
        match reply.get("found").map(String::as_str) {
            Some("1") => Ok(true),
            Some("0") => Ok(false),
            _ => Err(AstDbError::Protocol("del senza found".into())),
        }
    }

    /// Cancella `family/key` solo se vale ancora `expected`, nella stessa
    /// esecuzione del dialplan; `false` se la chiave manca o vale altro.
    pub async fn del_if(
        &self,
        family: &str,
        key: &str,
        expected: &str,
    ) -> Result<bool, AstDbError> {
        let family = relative_family(family)?;
        check_key(key)?;
        check_value(expected)?;
        let reply = self.single("delif", family, key, expected).await?;
        match reply.get("found").map(String::as_str) {
            Some("1") => Ok(true),
            Some("0") => Ok(false),
            _ => Err(AstDbError::Protocol("delif senza found".into())),
        }
    }

    /// Chiavi del primo livello sotto `family` (`DB_KEYS`) con i loro
    /// valori, nell'ordine di Asterisk; vuoto se la famiglia non ne ha.
    pub async fn tree(&self, family: &str) -> Result<Vec<(String, String)>, AstDbError> {
        let full = family.to_string();
        let family = relative_family(family)?;
        let collect = async {
            let (_waiting, mut replies) = self.start("tree", family, "", "").await?;
            let mut items = Vec::new();
            loop {
                let reply = replies
                    .recv()
                    .await
                    .ok_or_else(|| AstDbError::Protocol("risposte interrotte".into()))?;
                match reply.get("status").map(String::as_str) {
                    Some("item") => {
                        if items.len() >= MAX_TREE {
                            return Err(AstDbError::Protocol("troppe chiavi".into()));
                        }
                        let key = reply.get("key").cloned().unwrap_or_default();
                        let value = reply.get("value").cloned().unwrap_or_default();
                        items.push((key, value));
                    }
                    Some("ok") => {
                        let count = reply
                            .get("count")
                            .and_then(|count| count.parse::<usize>().ok());
                        if count != Some(items.len()) {
                            return Err(AstDbError::Protocol("conteggio diverso".into()));
                        }
                        return Ok(items);
                    }
                    // Elenco troncato dal dialplan: mai un elenco parziale.
                    _ => {
                        return Err(match reply.get("reason").map(String::as_str) {
                            Some("size") => AstDbError::TooLarge {
                                family: full.clone(),
                            },
                            Some("key") => AstDbError::InvalidKey {
                                family: full.clone(),
                                near: reply.get("key").cloned().unwrap_or_default(),
                            },
                            _ => AstDbError::Failed,
                        });
                    }
                }
            }
        };
        tokio::time::timeout(self.timeout, collect)
            .await
            .map_err(|_| AstDbError::Timeout)?
    }

    /// Operazione con una sola risposta (`status: ok`).
    async fn single(
        &self,
        op: &str,
        family: &str,
        key: &str,
        value: &str,
    ) -> Result<BTreeMap<String, String>, AstDbError> {
        let answer = async {
            let (_waiting, mut replies) = self.start(op, family, key, value).await?;
            let reply = replies
                .recv()
                .await
                .ok_or_else(|| AstDbError::Protocol("risposte interrotte".into()))?;
            match reply.get("status").map(String::as_str) {
                Some("ok") => Ok(reply),
                _ => Err(AstDbError::Failed),
            }
        };
        // Un solo tempo massimo per la creazione del canale e la risposta.
        tokio::time::timeout(self.timeout, answer)
            .await
            .map_err(|_| AstDbError::Timeout)?
    }

    /// Registra l'attesa e crea il canale; l'attesa resta finché vive il
    /// [`Waiting`] restituito.
    async fn start(
        &self,
        op: &str,
        family: &str,
        key: &str,
        value: &str,
    ) -> Result<(Waiting, UnboundedReceiver<BTreeMap<String, String>>), AstDbError> {
        let id = request_id();
        let (sender, receiver) = unbounded_channel();
        self.pending
            .lock()
            .map_err(|_| AstDbError::Protocol("stato interno non disponibile".into()))?
            .insert(id.clone(), sender);
        let waiting = Waiting {
            pending: self.pending.clone(),
            id: id.clone(),
        };
        let variables = BTreeMap::from([
            ("YGG_REQ".to_string(), id),
            ("YGG_OP".to_string(), op.to_string()),
            ("YGG_FAMILY".to_string(), family.to_string()),
            ("YGG_KEY".to_string(), key.to_string()),
            ("YGG_VALUE".to_string(), value.to_string()),
        ]);
        self.ari
            .originate(ENDPOINT, ASTDB_CONTEXT, RUN, &variables)
            .await?;
        Ok((waiting, receiver))
    }
}
