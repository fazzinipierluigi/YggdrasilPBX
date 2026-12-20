//! MongoDB degli script (§11.3, §16.3, §17.2, §19 della spec dei database).
//!
//! - **Connessione**: `ClientOptions` costruite campo per campo dalla
//!   stringa letta da `uri.rs` (mai la stringa così com'è); utente sempre
//!   dalla stringa (nessuna credenziale predefinita del driver); un client
//!   **in connessione diretta** per ogni host della stringa, tutti dal ponte
//!   SOCKS5 della corsa ([`super::bridge`]), che controlla ogni `CONNECT`;
//!   il TLS resta fra driver e database con il nome vero dell'host (quello
//!   mandato nel `CONNECT`).
//! - **Nessuna scoperta del replica set**: in topologia `Single` il driver
//!   non aggiunge mai i membri che il server annuncia. Si contattano solo
//!   gli host della stringa: un membro annunciato `….sock` (che il driver
//!   aprirebbe come socket Unix, fuori dal ponte) o migliaia di membri
//!   annunciati non aprono nulla. Scritture, e letture con la
//!   `readPreference` predefinita, vanno al primo host elencato che si
//!   dichiara primario scrivibile; nessun primario fra gli host → `network`
//!   con il motivo. Una `readPreference` che ammette i secondari, senza
//!   primario, legge dal primo host che risponde.
//! - **Operazioni**: `find` e `count` leggono; `insert`, `update` e
//!   `delete` scrivono con i comandi del server (`insert`, `update`,
//!   `delete`) e `maxTimeMS`: il server smette da sé allo scadere del tempo
//!   anche se la connessione è già chiusa. Nessuna sessione né transazione
//!   esposta allo script; nessun nuovo tentativo automatico.
//! - **Filtri e documenti** in Extended JSON v2 (rilassato o canonico);
//!   `$where`, `$function` e `$accumulator` rifiutati a ogni profondità.
//!   In uscita Extended JSON rilassato, un `Int64` oltre 2⁵³ come
//!   `{"$numberLong": …}`.
//! - **Errori**: mai il testo del driver; per `database` solo `errmsg` del
//!   server (mascherato dal mediatore) e il codice come `sqlstate`. Il
//!   driver non scrive nel log (`tracing-unstable` non attivo); il client
//!   SOCKS5 (`fast-socks5`) scrive con `log`, filtrato in `logging.rs`.

use std::fmt;
use std::future::IntoFuture;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures::TryStreamExt;
use mongodb::bson::{Bson, Document, doc, oid::ObjectId};
use mongodb::error::{ErrorKind, WriteFailure};
use mongodb::options::{
    AuthMechanism, ClientOptions, CountOptions, Credential, FindOptions, ServerAddress,
    ServerMonitoringMode, Socks5Proxy, Tls, TlsOptions,
};
use mongodb::{Client, Database};
use serde_json::{Map, Value, json};
use yggdrasil_heimdall::limits::{
    DB_CONNECT_TIMEOUT_S, MAX_DB_DOC_BYTES, MAX_DB_INSERT_DOCS, MAX_DB_ROWS,
};
use yggdrasil_sandbox::proto::DbRequest;

use super::DbFail;
use super::bridge::{Bridge, BridgeRun, BridgeTicket};
use super::connect::{DbCode, TlsPlan};
use super::uri::DbUri;

/// Operatori che eseguono JavaScript nel server MongoDB (Ruling 12).
const FORBIDDEN_OPERATORS: [&str; 3] = ["$where", "$function", "$accumulator"];
/// Byte del nome di una collezione, al più (il namespace di MongoDB ne
/// ammette 255 con il database).
const MAX_COLLECTION_BYTES: usize = 120;
/// Il più grande intero che JavaScript rappresenta esatto (2⁵³ − 1).
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

// ------------------------------------------------------------ controlli ----

/// `$where`, `$function` e `$accumulator` come chiave a qualunque profondità
/// (oggetti dentro liste comprese) → `invalid_request`.
pub(crate) fn reject_operators(value: &Value) -> Result<(), DbCode> {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if FORBIDDEN_OPERATORS.contains(&key.as_str()) {
                    return Err(DbCode::InvalidRequest);
                }
                reject_operators(inner)?;
            }
            Ok(())
        }
        Value::Array(items) => items.iter().try_for_each(reject_operators),
        _ => Ok(()),
    }
}

/// [`reject_operators`] con il messaggio per lo script.
fn operators_allowed(value: &Value) -> Result<(), DbFail> {
    reject_operators(value).map_err(|_| {
        DbFail::invalid(
            "operatore non ammesso: $where, $function e $accumulator eseguono codice nel server"
                .to_string(),
        )
    })
}

/// Nome della collezione: non vuoto, senza `$` né NUL, non `system.*`, al
/// più 120 byte.
pub(crate) fn check_collection(name: &str) -> Result<(), DbFail> {
    if name.is_empty()
        || name.len() > MAX_COLLECTION_BYTES
        || name.contains(['$', '\0'])
        || name.starts_with("system.")
    {
        return Err(DbFail::invalid(
            "nome di collezione non valido: non vuoto, senza $ né NUL, non system.*".to_string(),
        ));
    }
    Ok(())
}

/// Un oggetto (filtro, modifica, documento, proiezione, ordinamento) nei
/// limiti: oggetto JSON, al più 64 KiB (`limit`), senza operatori vietati.
fn check_object(value: &Value, what: &str) -> Result<(), DbFail> {
    if !value.is_object() {
        return Err(DbFail::invalid(format!("{what}: serve un oggetto")));
    }
    let bytes = serde_json::to_vec(value).map_or(usize::MAX, |v| v.len());
    if bytes > MAX_DB_DOC_BYTES {
        return Err(DbCode::Limit.into());
    }
    operators_allowed(value)
}

/// `update` vuole solo operatori (`$set`, `$inc`, …): un documento senza
/// operatori sarebbe una sostituzione, fuori da questo pezzo.
pub(crate) fn check_update(update: &Value) -> Result<(), DbFail> {
    check_object(update, "modifica")?;
    let ok = update
        .as_object()
        .is_some_and(|map| !map.is_empty() && map.keys().all(|key| key.starts_with('$')));
    if ok {
        Ok(())
    } else {
        Err(DbFail::invalid(
            "la modifica vuole operatori ($set, $inc, …): la sostituzione non è ammessa"
                .to_string(),
        ))
    }
}

/// La forma di una richiesta MongoDB (il figlio non è fidato): collezione,
/// oggetti, limiti, operatori. Le operazioni SQL passano.
pub(crate) fn check(req: &DbRequest) -> Result<(), DbFail> {
    match req {
        DbRequest::Find {
            collection,
            filter,
            projection,
            sort,
            skip,
            limit,
        } => {
            check_collection(collection)?;
            check_object(filter, "filtro")?;
            if let Some(projection) = projection {
                check_object(projection, "proiezione")?;
            }
            if let Some(sort) = sort {
                check_object(sort, "ordinamento")?;
            }
            if skip.is_some_and(|n| i64::try_from(n).is_err())
                || limit.is_some_and(|n| n == 0 || n as usize > MAX_DB_ROWS)
            {
                return Err(DbCode::InvalidRequest.into());
            }
            Ok(())
        }
        DbRequest::Count { collection, filter } => {
            check_collection(collection)?;
            check_object(filter, "filtro")
        }
        DbRequest::Insert {
            collection,
            documents,
        } => {
            check_collection(collection)?;
            if documents.is_empty() {
                return Err(DbFail::invalid("nessun documento da inserire".to_string()));
            }
            if documents.len() > MAX_DB_INSERT_DOCS {
                return Err(DbCode::Limit.into());
            }
            documents
                .iter()
                .try_for_each(|document| check_object(document, "documento"))
        }
        DbRequest::Update {
            collection,
            filter,
            update,
            ..
        } => {
            check_collection(collection)?;
            check_object(filter, "filtro")?;
            check_update(update)
        }
        DbRequest::Delete {
            collection, filter, ..
        } => {
            check_collection(collection)?;
            check_object(filter, "filtro")
        }
        DbRequest::Query { .. } | DbRequest::Execute { .. } | DbRequest::Batch { .. } => Ok(()),
    }
}

/// Impronta (per registro e audit) di filtro e modifica, o dei documenti;
/// mai il testo.
pub(crate) fn fingerprint(req: &DbRequest) -> String {
    let text = match req {
        DbRequest::Find { filter, .. }
        | DbRequest::Count { filter, .. }
        | DbRequest::Delete { filter, .. } => filter.to_string(),
        DbRequest::Update { filter, update, .. } => format!("{filter}\n{update}"),
        DbRequest::Insert { documents, .. } => Value::Array(documents.clone()).to_string(),
        DbRequest::Query { .. } | DbRequest::Execute { .. } | DbRequest::Batch { .. } => {
            return String::new();
        }
    };
    super::audit::fingerprint(&text)
}

// --------------------------------------------------------------- valori ----

/// Un oggetto in Extended JSON v2 (rilassato o canonico) come documento
/// BSON; una forma non valida (`{"$oid": 5}`) → `invalid_request`.
pub(crate) fn to_document(value: &Value) -> Result<Document, DbFail> {
    match Bson::try_from(value.clone()) {
        Ok(Bson::Document(document)) => Ok(document),
        _ => Err(DbFail::invalid(
            "Extended JSON non valido in un filtro o in un documento".to_string(),
        )),
    }
}

/// Un valore BSON in Extended JSON rilassato (§17.2), con un `Int64` oltre
/// 2⁵³ come `{"$numberLong": "…"}` (JavaScript non lo rappresenterebbe).
pub(crate) fn to_json(value: Bson) -> Value {
    match value {
        Bson::Document(document) => Value::Object(
            document
                .into_iter()
                .map(|(key, inner)| (key, to_json(inner)))
                .collect::<Map<String, Value>>(),
        ),
        Bson::Array(items) => Value::Array(items.into_iter().map(to_json).collect()),
        Bson::Int64(n) if n.unsigned_abs() > MAX_SAFE_INTEGER => {
            json!({ "$numberLong": n.to_string() })
        }
        other => other.into_relaxed_extjson(),
    }
}

/// Un numero di una risposta del server (`n`, `nModified`).
fn number(document: &Document, key: &str) -> u64 {
    match document.get(key) {
        Some(Bson::Int32(n)) => u64::try_from(*n).unwrap_or(0),
        Some(Bson::Int64(n)) => u64::try_from(*n).unwrap_or(0),
        Some(Bson::Double(n)) if *n >= 0.0 => *n as u64,
        _ => 0,
    }
}

// --------------------------------------------------------------- errori ----

/// Un errore del server con il suo codice: 18 → `auth`; 50
/// (`MaxTimeMSExpired`) → `timeout`; il resto `database` con `errmsg` e il
/// codice come `sqlstate`.
fn server_fail(code: i32, message: &str) -> DbFail {
    match code {
        18 => DbCode::Auth.into(),
        50 => DbCode::Timeout.into(),
        _ => DbFail {
            code: DbCode::Database,
            message: Some(message.to_string()),
            sqlstate: Some(code.to_string()),
            index: None,
        },
    }
}

/// Gli errori di scrittura nella risposta di un comando riuscito
/// (`writeErrors`, `writeConcernError`): il primo, come [`server_fail`].
fn write_errors(reply: &Document) -> Result<(), DbFail> {
    if let Ok(errors) = reply.get_array("writeErrors")
        && let Some(Bson::Document(first)) = errors.first()
    {
        return Err(server_fail(
            first.get_i32("code").unwrap_or(0),
            first.get_str("errmsg").unwrap_or(""),
        ));
    }
    if let Ok(error) = reply.get_document("writeConcernError") {
        return Err(server_fail(
            error.get_i32("code").unwrap_or(0),
            error.get_str("errmsg").unwrap_or(""),
        ));
    }
    Ok(())
}

// ----------------------------------------------------------- connessione ----

/// La `readPreference` della stringa ammette i secondari (`primaryPreferred`,
/// `secondary`, `secondaryPreferred`, `nearest`): senza primario fra gli
/// host elencati una lettura va al primo host che risponde.
fn secondary_ok(uri: &DbUri) -> bool {
    matches!(
        uri.option("readPreference"),
        Some("primaryPreferred" | "secondary" | "secondaryPreferred" | "nearest")
    )
}

/// Tempo per la chiusura ordinata di un client (sessioni chiuse, compiti
/// del driver fermati); poi il ponte taglia comunque i tunnel.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Il testo dell'errore senza primario fra gli host della stringa.
const NO_PRIMARY: &str = "nessun primario fra gli host della stringa di connessione: \
                          elencare nella stringa il primario del replica set";

/// L'esito del sondaggio degli host: il primo primario scrivibile e il
/// primo host che risponde, in ordine di stringa.
#[derive(Debug, Clone, Copy)]
struct Probe {
    primary: Option<usize>,
    reachable: usize,
}

/// Il client di un host della stringa, in connessione diretta.
struct Member {
    client: Client,
    database: Database,
}

/// Una connessione di una corsa verso MongoDB: un client del driver per
/// ogni host della stringa, **in connessione diretta** (topologia `Single`:
/// il driver non aggiunge mai i membri annunciati dal server, né TCP né su
/// socket Unix), tutti dal ponte; il biglietto del ponte; l'host scelto.
/// `Debug` senza nulla della stringa.
pub(crate) struct MongoConn {
    members: Vec<Member>,
    ticket: Option<BridgeTicket>,
    secondary_ok: bool,
    probe: Mutex<Option<Probe>>,
}

impl fmt::Debug for MongoConn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MongoConn")
            .field("open", &self.is_open())
            .field("members", &self.members.len())
            .finish_non_exhaustive()
    }
}

/// Il meccanismo d'autenticazione della stringa (`None`: quello che il
/// server propone).
fn mechanism(uri: &DbUri) -> Option<AuthMechanism> {
    match uri.option("authMechanism") {
        Some("SCRAM-SHA-1") => Some(AuthMechanism::ScramSha1),
        Some("SCRAM-SHA-256") => Some(AuthMechanism::ScramSha256),
        _ => None,
    }
}

/// Le opzioni del client verso un host: costruite campo per campo, in
/// connessione diretta, dal ponte con le credenziali della corsa.
fn options_for(
    uri: &DbUri,
    host: &(String, u16),
    plan: TlsPlan,
    bridge: &Bridge,
    ticket: &BridgeTicket,
) -> ClientOptions {
    let mut options = ClientOptions::default();
    options.hosts = vec![ServerAddress::Tcp {
        host: host.0.clone(),
        port: Some(host.1),
    }];
    // Mai la scoperta del replica set: i membri annunciati non si
    // contattano (un membro `….sock` sarebbe un socket Unix fuori dal
    // ponte; migliaia di membri, migliaia di monitor). `directConnection`
    // della stringa non conta.
    options.direct_connection = Some(true);
    // L'utente sempre dalla stringa; senza utente nessuna credenziale.
    options.credential = uri.username.as_ref().map(|user| {
        let mut credential = Credential::default();
        credential.username = Some(user.clone());
        credential.password = uri.password.as_ref().map(|p| p.as_str().to_string());
        credential.source = Some(
            uri.option("authSource")
                .or(uri.database.as_deref())
                .unwrap_or("admin")
                .to_string(),
        );
        credential.mechanism = mechanism(uri);
        credential
    });
    // Con la connessione diretta il driver controlla ancora il nome del
    // replica set contro `setName`.
    options.repl_set_name = uri.option("replicaSet").map(str::to_string);
    options.app_name = uri.option("appName").map(str::to_string);
    options.default_database = uri.database.clone();
    options.tls = Some(match plan {
        TlsPlan::Disable => Tls::Disabled,
        TlsPlan::NoVerify => Tls::Enabled(
            TlsOptions::builder()
                .allow_invalid_certificates(true)
                .build(),
        ),
        // MongoDB non ha «TLS se offerto» né la verifica della sola
        // catena: verifica completa, più stretta, mai più larga.
        TlsPlan::Verify | TlsPlan::VerifyCa | TlsPlan::Prefer => {
            Tls::Enabled(TlsOptions::default())
        }
    });
    // Le credenziali del ponte restano in `String` semplici dentro le
    // opzioni del driver: valgono una corsa sola e il driver le tiene
    // comunque in chiaro.
    options.socks5_proxy = Some(
        Socks5Proxy::builder()
            .host(bridge.addr().ip().to_string())
            .port(bridge.addr().port())
            .authentication((
                ticket.username.as_str().to_string(),
                ticket.password.as_str().to_string(),
            ))
            .build(),
    );
    let connect = Duration::from_secs(DB_CONNECT_TIMEOUT_S);
    options.connect_timeout = Some(connect);
    options.server_selection_timeout = Some(connect);
    options.max_pool_size = Some(1);
    options.min_pool_size = Some(0);
    options.retry_reads = Some(false);
    options.retry_writes = Some(false);
    options.server_monitoring_mode = Some(ServerMonitoringMode::Poll);
    options
}

impl MongoConn {
    /// Un client diretto per ogni host della stringa, tutti dal ponte con
    /// le credenziali di `run`; TLS secondo `plan` (deciso dalle ammissioni
    /// degli host della stringa e rifatto dal ponte a ogni `CONNECT`). Il
    /// driver apre le connessioni da sé, al primo bisogno.
    pub(crate) fn open(
        uri: &DbUri,
        plan: TlsPlan,
        bridge: &Bridge,
        run: BridgeRun,
    ) -> Result<MongoConn, DbFail> {
        let ticket = bridge.register(run);
        let mut members = Vec::with_capacity(uri.hosts.len());
        for host in &uri.hosts {
            let client = Client::with_options(options_for(uri, host, plan, bridge, &ticket))
                .map_err(|_| DbFail::code(DbCode::InvalidSecret))?;
            let database = client.default_database().ok_or(DbCode::InvalidSecret)?;
            members.push(Member { client, database });
        }
        if members.is_empty() {
            return Err(DbCode::InvalidSecret.into());
        }
        Ok(MongoConn {
            members,
            ticket: Some(ticket),
            secondary_ok: secondary_ok(uri),
            probe: Mutex::new(None),
        })
    }

    /// Aperta e utilizzabile (non chiusa, conto dei byte non superato).
    pub(crate) fn is_open(&self) -> bool {
        !self.members.is_empty() && self.ticket.as_ref().is_some_and(|t| !t.budget().exceeded())
    }

    /// Chiude la connessione a prescindere da operazioni in corso: il
    /// server le ferma da sé con `maxTimeMS`. Chiusura ordinata in un
    /// compito a parte (`Client::shutdown`, al più `CLOSE_TIMEOUT`), poi la
    /// revoca delle credenziali del ponte, che chiude ogni tunnel della
    /// corsa. `shutdown` chiude le sessioni con `endSessions` verso il
    /// server scelto dal driver: in topologia `Single` è sempre l'host
    /// elencato, dal ponte. Fuori da un runtime i client cadono e basta.
    pub(crate) fn close(&mut self) {
        let members = std::mem::take(&mut self.members);
        let ticket = self.ticket.take();
        if members.is_empty() {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let shutdowns = members.iter().map(|member| {
                    member
                        .client
                        .clone()
                        .shutdown()
                        .immediate(true)
                        .into_future()
                });
                let _ =
                    tokio::time::timeout(CLOSE_TIMEOUT, futures::future::join_all(shutdowns)).await;
                drop(members);
                drop(ticket);
            });
        }
    }

    /// Un errore del driver come codice (mai il suo testo).
    fn fail(&self, error: &mongodb::error::Error) -> DbFail {
        match error.kind.as_ref() {
            ErrorKind::Authentication { .. } => DbCode::Auth.into(),
            ErrorKind::Command(command) => server_fail(command.code, &command.message),
            ErrorKind::Write(WriteFailure::WriteError(write)) => {
                server_fail(write.code, &write.message)
            }
            ErrorKind::Write(WriteFailure::WriteConcernError(write)) => {
                server_fail(write.code, &write.message)
            }
            ErrorKind::InsertMany(many) => many
                .write_errors
                .as_ref()
                .and_then(|errors| errors.first())
                .map_or(DbCode::Database.into(), |first| {
                    server_fail(first.code, &first.message)
                }),
            // L'host non risponde: il rifiuto del ponte, se c'è.
            ErrorKind::ServerSelection { .. } => self
                .ticket
                .as_ref()
                .and_then(BridgeTicket::refusal)
                .unwrap_or(DbCode::Network)
                .into(),
            ErrorKind::InvalidTlsConfig { .. } => DbCode::Tls.into(),
            _ => {
                tracing::debug!("database: errore di MongoDB");
                DbCode::Network.into()
            }
        }
    }

    /// Il saluto a un host: `Ok(true)` se è un primario scrivibile (o uno
    /// standalone, o un `mongos`).
    async fn hello(&self, member: &Member) -> Result<bool, DbFail> {
        let admin = member.client.database("admin");
        let reply = match admin.run_command(doc! { "hello": 1 }).await {
            Ok(reply) => reply,
            // Server senza `hello` (prima della 4.4.2): il nome vecchio.
            Err(error) if matches!(error.kind.as_ref(), ErrorKind::Command(c) if c.code == 59) => {
                admin
                    .run_command(doc! { "isMaster": 1 })
                    .await
                    .map_err(|e| self.fail(&e))?
            }
            Err(error) => return Err(self.fail(&error)),
        };
        Ok(reply
            .get_bool("isWritablePrimary")
            .or_else(|_| reply.get_bool("ismaster"))
            .unwrap_or(false))
    }

    /// Sonda tutti gli host insieme; nessuno risponde → l'errore del primo.
    async fn sound(&self) -> Result<Probe, DbFail> {
        let replies =
            futures::future::join_all(self.members.iter().map(|member| self.hello(member))).await;
        let primary = replies.iter().position(|r| matches!(r, Ok(true)));
        let reachable = replies.iter().position(Result::is_ok);
        match (primary, reachable) {
            (_, Some(reachable)) => Ok(Probe { primary, reachable }),
            (_, None) => Err(replies
                .into_iter()
                .find_map(Result::err)
                .unwrap_or(DbCode::Network.into())),
        }
    }

    /// L'host di un'operazione: il primo primario elencato; per una lettura
    /// che ammette i secondari, senza primario, il primo host che risponde.
    /// Il sondaggio si ricorda fino al primo errore di rete.
    async fn member(&self, write: bool) -> Result<&Member, DbFail> {
        let cached = *crate::util::lock_unpoisoned(&self.probe);
        let probe = match cached {
            Some(probe) => probe,
            None => {
                let probe = self.sound().await?;
                *crate::util::lock_unpoisoned(&self.probe) = Some(probe);
                probe
            }
        };
        let index = match probe.primary {
            Some(index) => index,
            None if !write && self.secondary_ok => probe.reachable,
            None => {
                return Err(DbFail {
                    code: DbCode::Network,
                    message: Some(NO_PRIMARY.to_string()),
                    sqlstate: None,
                    index: None,
                });
            }
        };
        self.members.get(index).ok_or(DbFail::code(DbCode::Network))
    }

    /// Esegue `work` con il rifiuto del ponte e il conto dei byte da zero;
    /// conto superato → `network`; un errore di rete dimentica il sondaggio.
    async fn guarded<T>(&self, work: impl Future<Output = Result<T, DbFail>>) -> Result<T, DbFail> {
        if let Some(ticket) = &self.ticket {
            ticket.clear_refusal();
            ticket.budget().reset();
        }
        let mut result = work.await;
        if self
            .ticket
            .as_ref()
            .is_some_and(|ticket| ticket.budget().exceeded())
        {
            result = Err(DbCode::Network.into());
        }
        if result
            .as_ref()
            .is_err_and(|fail| fail.code == DbCode::Network)
        {
            *crate::util::lock_unpoisoned(&self.probe) = None;
        }
        result
    }

    /// `find`: al più `max_rows` documenti (letti fino a `max_rows + 1` per
    /// `truncated`), JSON oltre `max_bytes` → `too_large`; `maxTimeMS` fino a
    /// `until`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn find(
        &self,
        collection: &str,
        filter: Document,
        projection: Option<Document>,
        sort: Option<Document>,
        skip: Option<u64>,
        max_rows: usize,
        max_bytes: usize,
        until: Instant,
    ) -> Result<(Vec<Value>, bool), DbFail> {
        let mut options = FindOptions::default();
        options.projection = projection;
        options.sort = sort;
        options.skip = skip;
        options.limit = i64::try_from(max_rows + 1).ok();
        options.batch_size = u32::try_from(max_rows + 1).ok();
        let work = async {
            let member = self.member(false).await?;
            options.max_time = Some(time_left(until));
            let mut cursor = member
                .database
                .collection::<Document>(collection)
                .find(filter)
                .with_options(options)
                .await
                .map_err(|e| self.fail(&e))?;
            let mut docs = Vec::new();
            let mut bytes = 0usize;
            let mut truncated = false;
            while let Some(document) = cursor.try_next().await.map_err(|e| self.fail(&e))? {
                if docs.len() == max_rows {
                    truncated = true;
                    break;
                }
                let value = to_json(Bson::Document(document));
                bytes = bytes
                    .saturating_add(serde_json::to_vec(&value).map_or(usize::MAX, |v| v.len()));
                if bytes > max_bytes {
                    return Err(DbCode::TooLarge.into());
                }
                docs.push(value);
            }
            Ok((docs, truncated))
        };
        self.guarded(work).await
    }

    /// `count` con `maxTimeMS` fino a `until`.
    pub(crate) async fn count(
        &self,
        collection: &str,
        filter: Document,
        until: Instant,
    ) -> Result<u64, DbFail> {
        let work = async {
            let member = self.member(false).await?;
            let mut options = CountOptions::default();
            options.max_time = Some(time_left(until));
            member
                .database
                .collection::<Document>(collection)
                .count_documents(filter)
                .with_options(options)
                .await
                .map_err(|e| self.fail(&e))
        };
        self.guarded(work).await
    }

    /// Un comando di scrittura con `maxTimeMS` fino a `until`, verso il
    /// primario: la risposta, o il primo errore di scrittura.
    async fn write(&self, mut command: Document, until: Instant) -> Result<Document, DbFail> {
        let work = async {
            let member = self.member(true).await?;
            let millis = i64::try_from(time_left(until).as_millis()).unwrap_or(i64::MAX);
            command.insert("maxTimeMS", millis);
            let reply = member
                .database
                .run_command(command)
                .await
                .map_err(|e| self.fail(&e))?;
            write_errors(&reply)?;
            Ok(reply)
        };
        self.guarded(work).await
    }

    /// `insert`: un `_id` nuovo ai documenti che non l'hanno; gli id
    /// inseriti in Extended JSON rilassato.
    pub(crate) async fn insert(
        &self,
        collection: &str,
        documents: Vec<Document>,
        until: Instant,
    ) -> Result<Vec<Value>, DbFail> {
        let mut ids = Vec::with_capacity(documents.len());
        let mut list = Vec::with_capacity(documents.len());
        for document in documents {
            let document = if document.contains_key("_id") {
                document
            } else {
                let mut with_id = doc! { "_id": ObjectId::new() };
                with_id.extend(document);
                with_id
            };
            ids.push(to_json(document.get("_id").cloned().unwrap_or(Bson::Null)));
            list.push(Bson::Document(document));
        }
        self.write(
            doc! { "insert": collection, "documents": list, "ordered": true },
            until,
        )
        .await?;
        Ok(ids)
    }

    /// `update` con operatori: trovati, modificati e l'`_id` del documento
    /// creato da `upsert`, se c'è.
    pub(crate) async fn update(
        &self,
        collection: &str,
        filter: Document,
        update: Document,
        many: bool,
        upsert: bool,
        until: Instant,
    ) -> Result<(u64, u64, Option<Value>), DbFail> {
        let reply = self
            .write(
                doc! {
                    "update": collection,
                    "updates": [{ "q": filter, "u": update, "multi": many, "upsert": upsert }],
                    "ordered": true,
                },
                until,
            )
            .await?;
        let upserted = reply
            .get_array("upserted")
            .ok()
            .and_then(|list| list.first())
            .and_then(Bson::as_document)
            .and_then(|first| first.get("_id").cloned())
            .map(to_json);
        let n = number(&reply, "n");
        let matched = if upserted.is_some() {
            n.saturating_sub(1)
        } else {
            n
        };
        Ok((matched, number(&reply, "nModified"), upserted))
    }

    /// `delete`: uno solo, o tutti con `many`.
    pub(crate) async fn delete(
        &self,
        collection: &str,
        filter: Document,
        many: bool,
        until: Instant,
    ) -> Result<u64, DbFail> {
        let limit = if many { 0 } else { 1 };
        let reply = self
            .write(
                doc! {
                    "delete": collection,
                    "deletes": [{ "q": filter, "limit": limit }],
                    "ordered": true,
                },
                until,
            )
            .await?;
        Ok(number(&reply, "n"))
    }
}

impl Drop for MongoConn {
    fn drop(&mut self) {
        self.close();
    }
}

/// Il tempo che resta fino a `until`, almeno 1 ms (`maxTimeMS` 0 vorrebbe
/// dire «senza limite»).
fn time_left(until: Instant) -> Duration {
    until
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(1))
}

/// Il JSON di una richiesta convertito in BSON, prima dell'audit: una forma
/// non valida non apre la connessione né scrive l'audit.
pub(crate) enum Prepared {
    Find {
        filter: Document,
        projection: Option<Document>,
        sort: Option<Document>,
    },
    Count {
        filter: Document,
    },
    Insert {
        documents: Vec<Document>,
    },
    Update {
        filter: Document,
        update: Document,
    },
    Delete {
        filter: Document,
    },
}

impl Prepared {
    pub(crate) fn of(req: &DbRequest) -> Result<Prepared, DbFail> {
        let optional = |value: &Option<Value>| value.as_ref().map(to_document).transpose();
        Ok(match req {
            DbRequest::Find {
                filter,
                projection,
                sort,
                ..
            } => Prepared::Find {
                filter: to_document(filter)?,
                projection: optional(projection)?,
                sort: optional(sort)?,
            },
            DbRequest::Count { filter, .. } => Prepared::Count {
                filter: to_document(filter)?,
            },
            DbRequest::Insert { documents, .. } => Prepared::Insert {
                documents: documents
                    .iter()
                    .map(to_document)
                    .collect::<Result<_, _>>()?,
            },
            DbRequest::Update { filter, update, .. } => Prepared::Update {
                filter: to_document(filter)?,
                update: to_document(update)?,
            },
            DbRequest::Delete { filter, .. } => Prepared::Delete {
                filter: to_document(filter)?,
            },
            DbRequest::Query { .. } | DbRequest::Execute { .. } | DbRequest::Batch { .. } => {
                return Err(DbCode::NotGranted.into());
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(value: Value) -> Option<DbCode> {
        reject_operators(&value).err()
    }

    #[test]
    fn mongo_forbidden_operators_any_depth() {
        for op in FORBIDDEN_OPERATORS {
            // In testa, dentro `$and`, in una lista, in documenti annidati,
            // dentro `$expr` e in uno stadio.
            let cases = [
                json!({ op: "1" }),
                json!({ "$and": [{ "a": 1 }, { op: "x" }] }),
                json!({ "a": [1, [2, { op: {} }]] }),
                json!({ "a": { "b": { "c": { op: 1 } } } }),
                json!({ "$expr": { "$gt": [{ op: { "body": "f", "args": [], "lang": "js" } }, 0] } }),
                json!({ "$group": { "_id": 1, "x": { op: {} } } }),
            ];
            for case in cases {
                assert_eq!(code(case.clone()), Some(DbCode::InvalidRequest), "{case}");
                let fail = check(&DbRequest::Find {
                    collection: "c".to_string(),
                    filter: case,
                    projection: None,
                    sort: None,
                    skip: None,
                    limit: None,
                })
                .unwrap_err();
                assert_eq!(fail.code, DbCode::InvalidRequest);
                assert!(fail.message.is_some());
            }
        }
        // Nelle modifiche, nei documenti, nella proiezione.
        let update = DbRequest::Update {
            collection: "c".to_string(),
            filter: json!({}),
            update: json!({ "$set": { "a": { "$function": {} } } }),
            many: false,
            upsert: false,
        };
        assert_eq!(check(&update).unwrap_err().code, DbCode::InvalidRequest);
        let insert = DbRequest::Insert {
            collection: "c".to_string(),
            documents: vec![json!({ "a": 1 }), json!({ "b": [{ "$where": "x" }] })],
        };
        assert_eq!(check(&insert).unwrap_err().code, DbCode::InvalidRequest);
        let find = DbRequest::Find {
            collection: "c".to_string(),
            filter: json!({}),
            projection: Some(json!({ "x": { "$accumulator": {} } })),
            sort: None,
            skip: None,
            limit: None,
        };
        assert_eq!(check(&find).unwrap_err().code, DbCode::InvalidRequest);
        // Valori uguali al nome, chiavi simili: ammessi.
        assert_eq!(
            code(json!({ "a": "$where", "where": 1, "$whereabouts": 2 })),
            None
        );
        assert_eq!(code(json!({ "a": { "$in": ["$function"] } })), None);
    }

    #[test]
    fn mongo_update_without_operators_is_invalid() {
        let update = |u: Value| DbRequest::Update {
            collection: "c".to_string(),
            filter: json!({ "a": 1 }),
            update: u,
            many: false,
            upsert: false,
        };
        for bad in [
            json!({ "a": 2 }),
            json!({ "$set": { "a": 2 }, "b": 3 }),
            json!({}),
            json!([{ "$set": { "a": 1 } }]),
            json!("x"),
        ] {
            let fail = check(&update(bad.clone())).unwrap_err();
            assert_eq!(fail.code, DbCode::InvalidRequest, "{bad}");
        }
        assert!(check(&update(json!({ "$set": { "a": 2 }, "$inc": { "n": 1 } }))).is_ok());
    }

    #[test]
    fn mongo_collection_name_rules() {
        for bad in ["", "a$b", "a\0b", "system.users", "system.profile"] {
            assert!(check_collection(bad).is_err(), "{bad:?}");
        }
        assert!(check_collection(&"c".repeat(121)).is_err());
        for good in ["clienti", "chiamate.2026", "a-b_c", "systemx", "x.system.y"] {
            assert!(check_collection(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn mongo_limits_of_requests() {
        let insert = |n: usize| DbRequest::Insert {
            collection: "c".to_string(),
            documents: vec![json!({ "a": 1 }); n],
        };
        assert_eq!(check(&insert(0)).unwrap_err().code, DbCode::InvalidRequest);
        assert!(check(&insert(MAX_DB_INSERT_DOCS)).is_ok());
        assert_eq!(
            check(&insert(MAX_DB_INSERT_DOCS + 1)).unwrap_err().code,
            DbCode::Limit
        );
        let big = DbRequest::Count {
            collection: "c".to_string(),
            filter: json!({ "a": "x".repeat(MAX_DB_DOC_BYTES) }),
        };
        assert_eq!(check(&big).unwrap_err().code, DbCode::Limit);
        let find = |limit: Option<u32>| DbRequest::Find {
            collection: "c".to_string(),
            filter: json!({}),
            projection: None,
            sort: None,
            skip: None,
            limit,
        };
        assert!(check(&find(Some(1000))).is_ok());
        assert_eq!(
            check(&find(Some(0))).unwrap_err().code,
            DbCode::InvalidRequest
        );
        assert_eq!(
            check(&find(Some(1001))).unwrap_err().code,
            DbCode::InvalidRequest
        );
        let not_object = DbRequest::Count {
            collection: "c".to_string(),
            filter: json!([1]),
        };
        assert_eq!(check(&not_object).unwrap_err().code, DbCode::InvalidRequest);
    }

    #[test]
    fn mongo_extended_json_round_trip() {
        let oid = "65f0a1b2c3d4e5f607182930";
        let doc = to_document(&json!({
            "_id": { "$oid": oid },
            "quando": { "$date": "2026-12-19T10:00:00Z" },
            "grande": { "$numberLong": "9007199254740993" },
            "piccolo": { "$numberLong": "42" },
            "prezzo": { "$numberDecimal": "1.10" },
            "n": 3,
        }))
        .unwrap();
        assert!(matches!(doc.get("_id"), Some(Bson::ObjectId(_))));
        let back = to_json(Bson::Document(doc));
        assert_eq!(back["_id"], json!({ "$oid": oid }));
        assert_eq!(back["quando"], json!({ "$date": "2026-12-19T10:00:00Z" }));
        assert_eq!(back["grande"], json!({ "$numberLong": "9007199254740993" }));
        assert_eq!(back["piccolo"], json!(42));
        assert_eq!(back["prezzo"], json!({ "$numberDecimal": "1.10" }));
        assert_eq!(back["n"], json!(3));
        assert!(to_document(&json!({ "a": { "$oid": 5 } })).is_err());
        assert!(to_document(&json!([1])).is_err());
    }

    #[test]
    fn mongo_server_errors_have_no_driver_text() {
        assert_eq!(server_fail(18, "Authentication failed").code, DbCode::Auth);
        assert_eq!(
            server_fail(50, "operation exceeded time limit").code,
            DbCode::Timeout
        );
        let dup = server_fail(11000, "E11000 duplicate key");
        assert_eq!(dup.code, DbCode::Database);
        assert_eq!(dup.sqlstate.as_deref(), Some("11000"));
        let reply = doc! { "ok": 1, "n": 0, "writeErrors": [{ "index": 0, "code": 11000, "errmsg": "dup" }] };
        assert_eq!(write_errors(&reply).unwrap_err().code, DbCode::Database);
        assert!(write_errors(&doc! { "ok": 1, "n": 1 }).is_ok());
    }
}
