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
/// Context generato che controlla gli operatori e legge lo stato delle code.
pub const QUEUE_CONTEXT: &str = "ygg-queue";
/// Nome dell'evento di risposta di [`QUEUE_CONTEXT`].
pub const QUEUE_EVENT: &str = "YggQueue";
/// Context generato che attiva e disattiva il follow-me.
pub const FOLLOW_ME_CONTEXT: &str = "ygg-followme";
/// Nome dell'evento di risposta di [`FOLLOW_ME_CONTEXT`].
pub const FOLLOW_ME_EVENT: &str = "YggFollowMe";
/// Context generato che comanda il non disturbare.
pub const DND_CONTEXT: &str = "ygg-dnd";
/// Evento di [`DND_CONTEXT`] per `on`, `off`, `seed` e per gli errori di
/// ogni operazione; lo manda anche il codice del telefono, senza `req`.
pub const DND_EVENT: &str = "YggDnd";
/// Evento di [`DND_CONTEXT`] per `desk` e `clear` riusciti.
pub const DND_DESK_EVENT: &str = "YggDndDesk";
/// Context che creano canali di controllo: non sono chiamate.
const CONTROL_CONTEXTS: [&str; 4] = [ASTDB_CONTEXT, QUEUE_CONTEXT, FOLLOW_ME_CONTEXT, DND_CONTEXT];
/// Eventi di risposta dei control context.
const CONTROL_EVENTS: [&str; 5] = [
    ASTDB_EVENT,
    QUEUE_EVENT,
    FOLLOW_ME_EVENT,
    DND_EVENT,
    DND_DESK_EVENT,
];
/// Origini di una richiesta a [`DND_CONTEXT`] (`YGG_SRC`): `phone` lo
/// scrive solo il codice del telefono.
const DND_SOURCES: [&str; 4] = ["api", "panel", "tui", "sync"];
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
/// (`Local/answer@ygg-astdb-0000000a;1`, e così per `ygg-queue`,
/// `ygg-followme` e `ygg-dnd`): non sono chiamate, e registro chiamate e chiamate attive
/// li ignorano.
pub fn is_astdb_channel(name: &str) -> bool {
    name.strip_prefix("Local/")
        .and_then(|rest| rest.split_once('@'))
        .is_some_and(|(_, rest)| {
            CONTROL_CONTEXTS.iter().any(|context| {
                rest.strip_prefix(context)
                    .is_some_and(|rest| rest.starts_with('-'))
            })
        })
}

/// Azione su un operatore di coda, eseguita da [`QUEUE_CONTEXT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueOp {
    Add,
    Remove,
    Pause,
    Resume,
}

impl QueueOp {
    fn as_str(self) -> &'static str {
        match self {
            QueueOp::Add => "add",
            QueueOp::Remove => "remove",
            QueueOp::Pause => "pause",
            QueueOp::Resume => "resume",
        }
    }
}

/// Operazione sul non disturbare, eseguita da [`DND_CONTEXT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DndOp {
    /// Attiva (chiave `1` e spia accesa).
    On,
    /// Disattiva (chiave `0` e spia spenta).
    Off,
    /// Scrive `1` solo se la chiave manca, nella stessa esecuzione del
    /// dialplan; risponde con lo stato che resta.
    Seed,
    /// Cancella la chiave e spegne la spia (interno cancellato).
    Clear,
}

impl DndOp {
    fn as_str(self) -> &'static str {
        match self {
            DndOp::On => "on",
            DndOp::Off => "off",
            DndOp::Seed => "seed",
            DndOp::Clear => "clear",
        }
    }
}

/// Risposta di [`DND_CONTEXT`] a [`AstDbClient::dnd`]: `dnd` è lo stato
/// scritto (o rimasto, per `seed`), `prev` quello di prima. Per `clear`
/// (`YggDndDesk` con `status: ok`) entrambi `false`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DndReply {
    pub req: String,
    pub dnd: bool,
    pub prev: bool,
}

/// Un membro della coda come lo vede Asterisk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueMemberState {
    pub extension: String,
    pub paused: bool,
    /// Stato del telefono (`NOT_INUSE`, `INUSE`, `RINGING`, …).
    pub state: String,
}

/// Stato di una coda letto da Asterisk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueState {
    /// `false` se Asterisk non ha (ancora) caricato la coda: l'elenco vuoto
    /// non vuol dire che gli operatori siano usciti.
    pub exists: bool,
    pub members: Vec<QueueMemberState>,
    pub waiting: u32,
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

/// Slug: lo stesso insieme del filtro di `ygg-queue` e `ygg-followme`.
fn check_slug(slug: &str) -> Result<(), AstDbError> {
    if slug.is_empty()
        || !slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(AstDbError::InvalidInput("slug"));
    }
    Ok(())
}

/// Numero di coda o interno: lo stesso insieme del filtro del dialplan.
fn check_identifier(value: &str) -> Result<(), AstDbError> {
    if value.is_empty() || !value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(AstDbError::InvalidInput("identificatore"));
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
        if !CONTROL_EVENTS.contains(&eventname) || !is_astdb_channel(channel) {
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

    /// Esegue `op` sull'operatore `extension` della coda `queue` e
    /// restituisce l'esito di Asterisk (`ADDED`, `MEMBERALREADY`, `REMOVED`,
    /// `NOTINQUEUE`, `PAUSED`, `UNPAUSED`, `NOTFOUND`, …).
    pub async fn queue_op(
        &self,
        op: QueueOp,
        slug: &str,
        queue: &str,
        extension: &str,
    ) -> Result<String, AstDbError> {
        check_slug(slug)?;
        check_identifier(queue)?;
        check_identifier(extension)?;
        let variables = control_variables(
            op.as_str(),
            &[
                ("YGG_SLUG", slug),
                ("YGG_QUEUE", queue),
                ("YGG_EXT", extension),
            ],
        );
        let answer = async {
            let (_waiting, mut replies) = self.start_on(QUEUE_CONTEXT, variables).await?;
            let reply = next_reply(&mut replies).await?;
            match reply.get("status").map(String::as_str) {
                Some("ok") => reply
                    .get("result")
                    .cloned()
                    .ok_or_else(|| AstDbError::Protocol("coda senza result".into())),
                _ => Err(AstDbError::Failed),
            }
        };
        tokio::time::timeout(self.timeout, answer)
            .await
            .map_err(|_| AstDbError::Timeout)?
    }

    /// Membri della coda e chiamate in attesa.
    pub async fn queue_read(&self, slug: &str, queue: &str) -> Result<QueueState, AstDbError> {
        check_slug(slug)?;
        check_identifier(queue)?;
        let variables = control_variables("read", &[("YGG_SLUG", slug), ("YGG_QUEUE", queue)]);
        let collect = async {
            let (_waiting, mut replies) = self.start_on(QUEUE_CONTEXT, variables).await?;
            let mut members = Vec::new();
            loop {
                let reply = next_reply(&mut replies).await?;
                match reply.get("status").map(String::as_str) {
                    Some("item") => {
                        if members.len() >= MAX_TREE {
                            return Err(AstDbError::Protocol("troppi membri".into()));
                        }
                        let extension = reply
                            .get("member")
                            .filter(|member| !member.is_empty())
                            .cloned()
                            .ok_or_else(|| AstDbError::Protocol("membro senza nome".into()))?;
                        members.push(QueueMemberState {
                            extension,
                            paused: reply.get("paused").map(String::as_str) == Some("1"),
                            state: reply.get("state").cloned().unwrap_or_default(),
                        });
                    }
                    Some("ok") => {
                        let count = reply
                            .get("count")
                            .and_then(|count| count.parse::<usize>().ok());
                        if count != Some(members.len()) {
                            return Err(AstDbError::Protocol("conteggio diverso".into()));
                        }
                        return Ok(QueueState {
                            exists: reply.get("exists").map(String::as_str) == Some("1"),
                            members,
                            waiting: reply
                                .get("waiting")
                                .and_then(|waiting| waiting.parse().ok())
                                .unwrap_or(0),
                        });
                    }
                    _ => {
                        return Err(match reply.get("reason").map(String::as_str) {
                            Some("size") => AstDbError::TooLarge {
                                family: format!("coda {queue}"),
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

    /// Attiva o disattiva il follow-me dell'interno; restituisce lo stato
    /// scritto da Asterisk.
    pub async fn follow_me(
        &self,
        slug: &str,
        extension: &str,
        active: bool,
    ) -> Result<bool, AstDbError> {
        self.follow_me_op(if active { "on" } else { "off" }, slug, extension)
            .await
    }

    /// Scrive `1` solo se la chiave del follow-me manca, nella stessa
    /// esecuzione del dialplan; restituisce lo stato che resta in AstDB.
    pub async fn follow_me_seed(&self, slug: &str, extension: &str) -> Result<bool, AstDbError> {
        self.follow_me_op("seed", slug, extension).await
    }

    async fn follow_me_op(
        &self,
        op: &str,
        slug: &str,
        extension: &str,
    ) -> Result<bool, AstDbError> {
        check_slug(slug)?;
        check_identifier(extension)?;
        let variables = control_variables(op, &[("YGG_SLUG", slug), ("YGG_EXT", extension)]);
        let answer = async {
            let (_waiting, mut replies) = self.start_on(FOLLOW_ME_CONTEXT, variables).await?;
            let reply = next_reply(&mut replies).await?;
            match (
                reply.get("status").map(String::as_str),
                reply.get("active").map(String::as_str),
            ) {
                (Some("ok"), Some("1")) => Ok(true),
                (Some("ok"), Some("0")) => Ok(false),
                (Some("ok"), _) => Err(AstDbError::Protocol("follow-me senza active".into())),
                _ => Err(AstDbError::Failed),
            }
        };
        tokio::time::timeout(self.timeout, answer)
            .await
            .map_err(|_| AstDbError::Timeout)?
    }

    /// Esegue `op` sul non disturbare dell'interno via [`DND_CONTEXT`];
    /// `source` è l'origine del cambio (`api`, `panel`, `tui`, `sync`).
    /// Errori dal dialplan (`YggDnd` con `status: error`, per ogni
    /// operazione): [`AstDbError::Failed`].
    pub async fn dnd(
        &self,
        slug: &str,
        extension: &str,
        op: DndOp,
        source: &str,
    ) -> Result<DndReply, AstDbError> {
        check_slug(slug)?;
        check_identifier(extension)?;
        if !DND_SOURCES.contains(&source) {
            return Err(AstDbError::InvalidInput("origine"));
        }
        let variables = control_variables(
            op.as_str(),
            &[
                ("YGG_SLUG", slug),
                ("YGG_EXT", extension),
                ("YGG_SRC", source),
            ],
        );
        let reply = self.dnd_request(variables).await?;
        let req = reply.get("req").cloned().unwrap_or_default();
        // `YggDnd` riuscito: senza `status`, con `dnd` e `prev`.
        let flag = |name: &str| match reply.get(name).map(String::as_str) {
            Some("1") => Some(true),
            Some("0") => Some(false),
            _ => None,
        };
        if let (Some(dnd), Some(prev)) = (flag("dnd"), flag("prev")) {
            return Ok(DndReply { req, dnd, prev });
        }
        match (op, reply.get("status").map(String::as_str)) {
            // `clear` risponde `YggDndDesk` con `status: ok`.
            (DndOp::Clear, Some("ok")) => Ok(DndReply {
                req,
                dnd: false,
                prev: false,
            }),
            _ => Err(AstDbError::Protocol(
                "non disturbare senza dnd o prev".into(),
            )),
        }
    }

    /// Riallinea la spia della postazione `desk` al non disturbare di chi
    /// la occupa (spenta se è libera) via [`DND_CONTEXT`].
    pub async fn dnd_desk(&self, slug: &str, desk: &str) -> Result<(), AstDbError> {
        check_slug(slug)?;
        check_identifier(desk)?;
        let variables = control_variables("desk", &[("YGG_SLUG", slug), ("YGG_EXT", desk)]);
        let reply = self.dnd_request(variables).await?;
        match reply.get("status").map(String::as_str) {
            Some("ok") => Ok(()),
            _ => Err(AstDbError::Protocol("postazione senza status".into())),
        }
    }

    /// Una richiesta a [`DND_CONTEXT`] e la sua risposta, `YggDnd` o
    /// `YggDndDesk` con lo stesso `req`; `status: error` è
    /// [`AstDbError::Failed`].
    async fn dnd_request(
        &self,
        variables: BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, AstDbError> {
        let answer = async {
            let (_waiting, mut replies) = self.start_on(DND_CONTEXT, variables).await?;
            let reply = next_reply(&mut replies).await?;
            match reply.get("status").map(String::as_str) {
                Some("error") => Err(AstDbError::Failed),
                _ => Ok(reply),
            }
        };
        tokio::time::timeout(self.timeout, answer)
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
            let reply = next_reply(&mut replies).await?;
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
        let variables = control_variables(
            op,
            &[
                ("YGG_FAMILY", family),
                ("YGG_KEY", key),
                ("YGG_VALUE", value),
            ],
        );
        self.start_on(ASTDB_CONTEXT, variables).await
    }

    /// Registra l'attesa e crea il canale `Local/answer@{context}`, che esegue
    /// `run@{context}` con `variables` e l'identificativo della richiesta.
    async fn start_on(
        &self,
        context: &str,
        mut variables: BTreeMap<String, String>,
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
        variables.insert("YGG_REQ".to_string(), id);
        let endpoint = format!("Local/answer@{context}");
        self.ari
            .originate(&endpoint, context, RUN, &variables)
            .await?;
        Ok((waiting, receiver))
    }
}

/// Variabili di una richiesta di controllo, senza `YGG_REQ`.
fn control_variables(op: &str, fields: &[(&str, &str)]) -> BTreeMap<String, String> {
    fields
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .chain([("YGG_OP".to_string(), op.to_string())])
        .collect()
}

async fn next_reply(
    replies: &mut UnboundedReceiver<BTreeMap<String, String>>,
) -> Result<BTreeMap<String, String>, AstDbError> {
    replies
        .recv()
        .await
        .ok_or_else(|| AstDbError::Protocol("risposte interrotte".into()))
}
