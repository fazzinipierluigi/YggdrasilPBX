//! Client minimo verso l'Asterisk Manager Interface (AMI), solo per AstDB:
//! `DBGet`, `DBPut`, `DBDel` e `DBGetTree`.
//!
//! ARI non basta: su Asterisk 22 `POST /asterisk/variable` con `DB(…)` è
//! bloccato senza `live_dangerously = yes` (e risponde comunque 204), e
//! `GET /asterisk/variable` non valuta funzioni. Le azioni DB di AMI sono
//! native e richiedono solo il permesso `system`. Vedi
//! `docs/superpowers/specs/2026-11-01-phase2-extensions-design.md`
//! (hot desking).
//!
//! Un'operazione è una sessione ([`AmiClient::connect`]): connessione in
//! loopback, login MD5 sul `Challenge` (il secret non viaggia in chiaro),
//! `Events: off` (nessun evento asincrono), le azioni, `Logoff`. L'intera
//! sessione sta dentro [`SESSION_TIMEOUT`], contato dalla connessione. I
//! metodi di [`AmiClient`] con lo stesso nome sono una sessione da una sola
//! azione. Famiglie, chiavi, valori e credenziali con CR o LF sono
//! rifiutati prima di scrivere: nel protocollo AMI un a capo inizierebbe un
//! nuovo campo o una nuova azione. Ogni riga letta ha un tetto
//! ([`MAX_LINE`]).

use md5::Digest;
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::Instant;

/// Tempo massimo di una sessione intera (connessione, login, azioni). AMI
/// gira in loopback: 5 s bastano anche per una decina di azioni e tengono
/// limitata l'attesa con un Asterisk bloccato.
pub const SESSION_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Byte massimi di una riga letta: le righe di AMI per AstDB sono corte.
pub const MAX_LINE: usize = 8192;

/// Messaggio di Asterisk quando la chiave non esiste (`DBGet`).
const NOT_FOUND: &str = "Database entry not found";

/// Messaggio di Asterisk 22 per `DBDel` di una chiave assente. Lo stesso
/// testo coprirebbe un errore di SQLite nella cancellazione: AMI non li
/// distingue, e in entrambi i casi la chiave non è stata cancellata.
const NOT_DELETED: &str = "Database entry could not be deleted";

/// Campi massimi di un messaggio e messaggi massimi di una risposta: un
/// server che non smette di scrivere non tiene il client in memoria
/// illimitata (oltre al timeout).
const MAX_FIELDS: usize = 64;
const MAX_MESSAGES: usize = 100_000;

#[derive(Debug, Error)]
pub enum AmiError {
    #[error("AMI non raggiungibile: {0}")]
    Io(#[from] std::io::Error),

    #[error("AMI non ha risposto in tempo")]
    Timeout,

    #[error("credenziali AMI non valide")]
    Unauthorized,

    #[error("AMI ha rifiutato l'azione {action}: {message}")]
    Action {
        action: &'static str,
        message: String,
    },

    #[error("risposta AMI non valida: {0}")]
    Protocol(String),

    #[error("valore non ammesso verso AMI: {0}")]
    InvalidInput(&'static str),
}

/// Client AMI: indirizzo `host:porta` e credenziali di `manager.conf`.
/// `Debug` non mostra la password.
#[derive(Clone)]
pub struct AmiClient {
    address: String,
    username: String,
    password: String,
}

impl std::fmt::Debug for AmiClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AmiClient")
            .field("address", &self.address)
            .field("username", &self.username)
            .field("password", &"***REDATTO***")
            .finish()
    }
}

/// Messaggio AMI: campi `Nome: valore` nell'ordine ricevuto.
type Message = Vec<(String, String)>;

fn field<'a>(message: &'a Message, name: &str) -> Option<&'a str> {
    message
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Rifiuta CR e LF (che spezzerebbero il messaggio) e i valori vuoti dove
/// non sono ammessi.
fn check(value: &str, what: &'static str, allow_empty: bool) -> Result<(), AmiError> {
    if value.contains(['\r', '\n']) || (!allow_empty && value.is_empty()) {
        return Err(AmiError::InvalidInput(what));
    }
    Ok(())
}

static NEXT_ACTION_ID: AtomicU64 = AtomicU64::new(1);

fn action_id() -> String {
    format!("ygg-{}", NEXT_ACTION_ID.fetch_add(1, Ordering::Relaxed))
}

/// `md5(challenge + secret)` in esadecimale minuscolo, come lo verifica
/// Asterisk per `AuthType: MD5`.
fn md5_key(challenge: &str, secret: &str) -> String {
    md5::Md5::digest(format!("{challenge}{secret}").as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl AmiClient {
    pub fn new(
        address: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            address: address.into(),
            username: username.into(),
            password: password.into(),
        }
    }

    /// Apre una sessione autenticata. Da qui parte [`SESSION_TIMEOUT`].
    pub async fn connect(&self) -> Result<AmiSession, AmiError> {
        check(&self.username, "utente", false)?;
        check(&self.password, "password", false)?;
        let deadline = Instant::now() + SESSION_TIMEOUT;
        let connection = tokio::time::timeout_at(deadline, self.login())
            .await
            .map_err(|_| AmiError::Timeout)??;
        Ok(AmiSession {
            connection,
            deadline,
        })
    }

    async fn login(&self) -> Result<Connection, AmiError> {
        let stream = TcpStream::connect(&self.address).await?;
        let (read, write) = stream.into_split();
        let mut connection = Connection {
            reader: BufReader::new(read),
            writer: write,
        };
        let banner = connection.line().await?;
        if !banner.starts_with("Asterisk Call Manager/") {
            return Err(AmiError::Protocol("banner AMI assente".into()));
        }
        let challenge = connection
            .request("Challenge", &[("AuthType", "MD5")])
            .await?;
        let challenge = match field(&challenge, "Response") {
            Some(response) if response.eq_ignore_ascii_case("Success") => {
                field(&challenge, "Challenge")
                    .filter(|value| !value.is_empty() && !value.contains(['\r', '\n']))
                    .ok_or_else(|| AmiError::Protocol("challenge AMI assente".into()))?
                    .to_string()
            }
            _ => return Err(AmiError::Protocol("challenge AMI rifiutato".into())),
        };
        let key = md5_key(&challenge, &self.password);
        let login = connection
            .request(
                "Login",
                &[
                    ("AuthType", "MD5"),
                    ("Username", self.username.as_str()),
                    ("Key", key.as_str()),
                    ("Events", "off"),
                ],
            )
            .await?;
        match field(&login, "Response") {
            Some(response) if response.eq_ignore_ascii_case("Success") => Ok(connection),
            Some(response) if response.eq_ignore_ascii_case("Error") => Err(AmiError::Unauthorized),
            _ => Err(AmiError::Protocol("risposta al login inattesa".into())),
        }
    }

    /// Valore di `family/key` in una sessione da un'azione.
    pub async fn db_get(&self, family: &str, key: &str) -> Result<Option<String>, AmiError> {
        check(family, "famiglia", false)?;
        check(key, "chiave", false)?;
        let mut session = self.connect().await?;
        let result = session.db_get(family, key).await;
        session.close().await;
        result
    }

    pub async fn db_put(&self, family: &str, key: &str, value: &str) -> Result<(), AmiError> {
        check(family, "famiglia", false)?;
        check(key, "chiave", false)?;
        check(value, "valore", true)?;
        let mut session = self.connect().await?;
        let result = session.db_put(family, key, value).await;
        session.close().await;
        result
    }

    pub async fn db_del(&self, family: &str, key: &str) -> Result<bool, AmiError> {
        check(family, "famiglia", false)?;
        check(key, "chiave", false)?;
        let mut session = self.connect().await?;
        let result = session.db_del(family, key).await;
        session.close().await;
        result
    }

    pub async fn db_get_tree(&self, family: &str) -> Result<Vec<(String, String)>, AmiError> {
        check(family, "famiglia", false)?;
        let mut session = self.connect().await?;
        let result = session.db_get_tree(family).await;
        session.close().await;
        result
    }
}

/// Sessione AMI autenticata: le azioni condividono connessione, login e
/// scadenza ([`SESSION_TIMEOUT`] dalla connessione).
pub struct AmiSession {
    connection: Connection,
    deadline: Instant,
}

impl AmiSession {
    /// Valore di `family/key`, `None` se la chiave non esiste.
    pub async fn db_get(&mut self, family: &str, key: &str) -> Result<Option<String>, AmiError> {
        check(family, "famiglia", false)?;
        check(key, "chiave", false)?;
        match self
            .run("DBGet", &[("Family", family), ("Key", key)], true)
            .await?
        {
            Reply::NotFound => Ok(None),
            Reply::Done(events) => {
                let value = events
                    .iter()
                    .find(|event| field(event, "Event") == Some("DBGetResponse"))
                    .and_then(|event| field(event, "Val"))
                    .ok_or_else(|| AmiError::Protocol("DBGet senza DBGetResponse".into()))?;
                Ok(Some(value.to_string()))
            }
        }
    }

    /// Scrive `family/key` = `value`.
    pub async fn db_put(&mut self, family: &str, key: &str, value: &str) -> Result<(), AmiError> {
        check(family, "famiglia", false)?;
        check(key, "chiave", false)?;
        check(value, "valore", true)?;
        match self
            .run(
                "DBPut",
                &[("Family", family), ("Key", key), ("Val", value)],
                false,
            )
            .await?
        {
            Reply::Done(_) => Ok(()),
            Reply::NotFound => Err(AmiError::Action {
                action: "DBPut",
                message: NOT_FOUND.to_string(),
            }),
        }
    }

    /// Cancella `family/key`; `false` se la chiave non esisteva.
    pub async fn db_del(&mut self, family: &str, key: &str) -> Result<bool, AmiError> {
        check(family, "famiglia", false)?;
        check(key, "chiave", false)?;
        match self
            .run("DBDel", &[("Family", family), ("Key", key)], false)
            .await?
        {
            Reply::Done(_) => Ok(true),
            Reply::NotFound => Ok(false),
        }
    }

    /// Chiavi (relative a `family`) e valori sotto `family`, nell'ordine di
    /// Asterisk; vuoto se la famiglia non esiste. Le sottofamiglie
    /// compaiono con il loro percorso (`sotto/chiave`).
    pub async fn db_get_tree(&mut self, family: &str) -> Result<Vec<(String, String)>, AmiError> {
        check(family, "famiglia", false)?;
        let events = match self.run("DBGetTree", &[("Family", family)], true).await? {
            Reply::NotFound => return Ok(Vec::new()),
            Reply::Done(events) => events,
        };
        // Asterisk riporta la chiave completa (`/ygg/acme/hotdesk/200`).
        let prefix = format!("/{}/", family.trim_matches('/'));
        let mut entries = Vec::new();
        for event in &events {
            if field(event, "Event") != Some("DBGetTreeResponse") {
                continue;
            }
            let key = field(event, "Key")
                .ok_or_else(|| AmiError::Protocol("DBGetTreeResponse senza Key".into()))?;
            let Some(relative) = key.strip_prefix(&prefix) else {
                continue;
            };
            entries.push((
                relative.to_string(),
                field(event, "Val").unwrap_or_default().to_string(),
            ));
        }
        Ok(entries)
    }

    /// `Logoff` di cortesia, entro la scadenza della sessione: la sessione
    /// si chiude comunque con la connessione.
    pub async fn close(mut self) {
        let _ = tokio::time::timeout_at(
            self.deadline,
            self.connection.send("Logoff", &action_id(), &[]),
        )
        .await;
    }

    async fn run(
        &mut self,
        action: &'static str,
        fields: &[(&str, &str)],
        list: bool,
    ) -> Result<Reply, AmiError> {
        tokio::time::timeout_at(self.deadline, self.connection.action(action, fields, list))
            .await
            .map_err(|_| AmiError::Timeout)?
    }
}

/// Esito di un'azione riuscita: gli eventi della lista (vuoto per le azioni
/// senza lista) o la chiave inesistente.
enum Reply {
    Done(Vec<Message>),
    NotFound,
}

struct Connection {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
}

impl Connection {
    /// Una riga, al massimo [`MAX_LINE`] byte.
    async fn line(&mut self) -> Result<String, AmiError> {
        let mut buffer = Vec::new();
        let limit = u64::try_from(MAX_LINE + 1).unwrap_or(u64::MAX);
        let read = (&mut self.reader)
            .take(limit)
            .read_until(b'\n', &mut buffer)
            .await?;
        if read == 0 {
            return Err(AmiError::Protocol("connessione chiusa da Asterisk".into()));
        }
        if buffer.last() != Some(&b'\n') {
            return Err(AmiError::Protocol(if buffer.len() > MAX_LINE {
                "riga AMI troppo lunga".into()
            } else {
                "connessione chiusa da Asterisk".into()
            }));
        }
        let line = String::from_utf8_lossy(&buffer);
        Ok(line.trim_end_matches(['\r', '\n']).to_string())
    }

    /// Messaggio fino alla riga vuota.
    async fn message(&mut self) -> Result<Message, AmiError> {
        let mut message = Message::new();
        loop {
            let line = self.line().await?;
            if line.is_empty() {
                if message.is_empty() {
                    continue;
                }
                return Ok(message);
            }
            if message.len() >= MAX_FIELDS {
                return Err(AmiError::Protocol("messaggio AMI troppo lungo".into()));
            }
            let (key, value) = line.split_once(':').unwrap_or((line.as_str(), ""));
            message.push((key.trim().to_string(), value.trim_start().to_string()));
        }
    }

    async fn send(
        &mut self,
        action: &str,
        id: &str,
        fields: &[(&str, &str)],
    ) -> Result<(), AmiError> {
        let mut text = format!("Action: {action}\r\nActionID: {id}\r\n");
        for (name, value) in fields {
            text.push_str(name);
            text.push_str(": ");
            text.push_str(value);
            text.push_str("\r\n");
        }
        text.push_str("\r\n");
        self.writer.write_all(text.as_bytes()).await?;
        Ok(())
    }

    /// Risposta (`Response:`) all'azione `id`, saltando gli altri messaggi.
    async fn response(&mut self, id: &str) -> Result<Message, AmiError> {
        for _ in 0..MAX_MESSAGES {
            let message = self.message().await?;
            if field(&message, "Response").is_some() && field(&message, "ActionID") == Some(id) {
                return Ok(message);
            }
        }
        Err(AmiError::Protocol("risposta AMI assente".into()))
    }

    async fn request(
        &mut self,
        action: &str,
        fields: &[(&str, &str)],
    ) -> Result<Message, AmiError> {
        let id = action_id();
        self.send(action, &id, fields).await?;
        self.response(&id).await
    }

    async fn action(
        &mut self,
        action: &'static str,
        fields: &[(&str, &str)],
        list: bool,
    ) -> Result<Reply, AmiError> {
        let id = action_id();
        self.send(action, &id, fields).await?;
        let response = self.response(&id).await?;
        let message = field(&response, "Message").unwrap_or_default().to_string();
        match field(&response, "Response") {
            Some(value) if value.eq_ignore_ascii_case("Success") => {}
            Some(value) if value.eq_ignore_ascii_case("Error") => {
                if message == NOT_FOUND || (action == "DBDel" && message == NOT_DELETED) {
                    return Ok(Reply::NotFound);
                }
                return Err(AmiError::Action { action, message });
            }
            _ => {
                return Err(AmiError::Protocol(format!(
                    "risposta inattesa all'azione {action}"
                )));
            }
        }
        let is_list =
            field(&response, "EventList").is_some_and(|v| v.eq_ignore_ascii_case("start"));
        if !list || !is_list {
            return Ok(Reply::Done(Vec::new()));
        }
        // Eventi della lista fino a quello con `EventList: Complete`.
        let mut events = Vec::new();
        for _ in 0..MAX_MESSAGES {
            let event = self.message().await?;
            if field(&event, "ActionID") != Some(id.as_str()) {
                continue;
            }
            if field(&event, "EventList").is_some_and(|v| v.eq_ignore_ascii_case("Complete")) {
                return Ok(Reply::Done(events));
            }
            events.push(event);
        }
        Err(AmiError::Protocol("lista AMI senza fine".into()))
    }
}
