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
//! mediatore di una corsa ([`DbMediator`]), il parser delle stringhe di
//! connessione ([`uri`]), gli indirizzi del MongoDB del centralino
//! ([`own_mongo`]), la connessione controllata ([`connect`]), PostgreSQL
//! ([`pg`]), MySQL e MariaDB ([`mysql`]), SQL Server ([`mssql`]), MongoDB
//! ([`mongo`]) con il ponte SOCKS5 che controlla ogni sua connessione
//! ([`bridge`]), i valori ([`value`]) e l'audit delle scritture
//! ([`audit`]).

pub mod audit;
pub mod bridge;
pub mod connect;
pub(crate) mod mongo;
pub(crate) mod mssql;
pub(crate) mod mysql;
pub mod own_mongo;
pub(crate) mod pg;
pub mod uri;
pub mod value;

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use yggdrasil_heimdall::limits::{
    DEFAULT_DB_ROWS, MAX_DB_BATCH, MAX_DB_PARAMS, MAX_DB_PARAMS_BYTES, MAX_DB_RESPONSE_BYTES,
    MAX_DB_ROWS, MAX_DB_RUN_BYTES, MAX_DB_SQL_BYTES, MAX_DB_WIRE_BYTES, MAX_LOGGED_DB_SQL,
    MAX_SCRIPT_DB_CONNECTS, MAX_SCRIPT_DB_OPS,
};
use yggdrasil_heimdall::ports::{ScriptOrigin, SecretPort};
use yggdrasil_heimdall::runs::ScriptDbRecord;
use yggdrasil_sandbox::proto::{DbReplyError, DbRequest};
use yggdrasil_telephony::security::Cidr;
use yggdrasil_vault::SecretKind;
use yggdrasil_wire::scripts::{DatabaseGrant, DbEngine, NetworkGrant, Scheme};
use zeroize::Zeroizing;

use self::audit::{AuditTarget, AuditWrite, DbAuditSink};
use self::bridge::{Bridge, BridgeRun, BridgeSlot};
use self::connect::{ConnectCtx, DbCode, WireBudget, resolve_checked, same_host};
use self::mongo::{MongoConn, Prepared};
use self::mssql::{MsConn, RouteScope};
use self::mysql::MyConn;
use self::pg::PgConn;
use self::uri::DbUri;
use crate::scripts::mediate::Mediator;
use crate::services::scripts::db_hosts_covered;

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

// ------------------------------------------------------------- mediatore ----

/// Margine fra il tempo di un'operazione e quello del passo (§19): il
/// server risponde `timeout` prima che il passo finisca.
const STEP_MARGIN: Duration = Duration::from_millis(100);
/// Caratteri del nome del permesso nel registro.
const MAX_GRANT_CHARS: usize = 64;
/// Caratteri del messaggio del database (§20.2), al più.
const MAX_DB_MESSAGE_CHARS: usize = 512;

/// Un'operazione fallita: codice e, solo per `database`, `invalid_request`
/// e `unsupported_type`, il messaggio (non ancora mascherato); `sqlstate`
/// del database; `index` dell'enunciato di `batch`. `Debug` senza il
/// messaggio.
pub(crate) struct DbFail {
    pub code: DbCode,
    pub message: Option<String>,
    pub sqlstate: Option<String>,
    pub index: Option<u32>,
}

impl DbFail {
    pub(crate) fn code(code: DbCode) -> DbFail {
        DbFail {
            code,
            message: None,
            sqlstate: None,
            index: None,
        }
    }

    pub(crate) fn invalid(message: String) -> DbFail {
        DbFail {
            code: DbCode::InvalidRequest,
            message: Some(message),
            sqlstate: None,
            index: None,
        }
    }
}

impl fmt::Debug for DbFail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbFail")
            .field("code", &self.code)
            .field("message", &self.message.is_some())
            .field("sqlstate", &self.sqlstate)
            .field("index", &self.index)
            .finish()
    }
}

impl From<DbCode> for DbFail {
    fn from(code: DbCode) -> Self {
        DbFail::code(code)
    }
}

/// Quello che serve al [`DbMediator`] di una corsa: tenant e script, i
/// permessi letti all'inizio del passo, il portafoglio, la fine del passo,
/// l'origine (per l'audit), dove scrivere l'audit e il contesto della
/// connessione controllata.
pub struct DbRunContext {
    pub tenant: String,
    pub script_id: String,
    pub script_name: String,
    pub grants: Vec<DatabaseGrant>,
    pub network: Vec<NetworkGrant>,
    pub secrets: Arc<dyn SecretPort>,
    pub deadline: Instant,
    pub origin: ScriptOrigin,
    pub audit: Arc<dyn DbAuditSink>,
    pub connect: ConnectCtx,
    /// Il ponte SOCKS5 di MongoDB dello stato condiviso (creato al primo
    /// uso).
    pub bridge: BridgeSlot,
}

impl fmt::Debug for DbRunContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbRunContext")
            .field("tenant", &self.tenant)
            .field("script_id", &self.script_id)
            .field("grants", &self.grants.len())
            .finish_non_exhaustive()
    }
}

/// Una connessione aperta, per motore.
pub(crate) enum Conn {
    Pg(PgConn),
    My(MyConn),
    Ms(MsConn),
    Mongo(MongoConn),
}

impl Conn {
    fn close(&mut self) {
        match self {
            Conn::Pg(conn) => conn.close(),
            Conn::My(conn) => conn.close(),
            Conn::Ms(conn) => conn.close(),
            Conn::Mongo(conn) => conn.close(),
        }
    }
}

/// Un permesso usato nella corsa: la stringa letta (in memoria azzerata
/// alla caduta) e la connessione, se aperta.
struct GrantState {
    name: String,
    uri: DbUri,
    conn: Option<Conn>,
}

/// Il database di una corsa (§11, §18-§22 della spec dei database): conta
/// operazioni, aperture e byte; apre le connessioni alla prima operazione
/// di ogni permesso e le tiene per la corsa; aggiunge alla maschera della
/// corsa stringa e password, e l'utente nei soli testi (P6, §20.3); scrive
/// l'audit prima di ogni scrittura; applica i limiti durante la lettura;
/// chiude tutto alla
/// caduta (anche per uccisione del passo), annullando sul server
/// l'operazione in corso. `Debug` senza stringhe né valori.
pub struct DbMediator {
    ctx: DbRunContext,
    states: Vec<GrantState>,
    ops: usize,
    writes: usize,
    connects: usize,
    run_bytes: usize,
    /// L'operazione in corso con il suo inizio: se il passo scade, va nel
    /// registro come `timeout` ([`DbMediator::interrupted`]); con il testo
    /// SQL da rimascherare (il permesso entra nella maschera durante
    /// l'operazione).
    pending: Option<(Instant, ScriptDbRecord, String)>,
}

impl fmt::Debug for DbMediator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbMediator")
            .field("ops", &self.ops)
            .field("writes", &self.writes)
            .field("connects", &self.connects)
            .field("run_bytes", &self.run_bytes)
            .finish_non_exhaustive()
    }
}

/// Operazione SQL (`query`, `execute`, `batch`) e non MongoDB.
fn is_sql(req: &DbRequest) -> bool {
    matches!(
        req,
        DbRequest::Query { .. } | DbRequest::Execute { .. } | DbRequest::Batch { .. }
    )
}

/// Testo SQL e parametri nei limiti (§19): testo oltre 16 KiB, più di 100
/// parametri o parametri oltre 64 KiB in tutto (un testo da solo oltre 64
/// KiB compreso) → `limit`.
fn check_statement(sql: &str, params: &[Value]) -> Result<(), DbFail> {
    if sql.len() > MAX_DB_SQL_BYTES || params.len() > MAX_DB_PARAMS {
        return Err(DbCode::Limit.into());
    }
    let bytes: usize = params
        .iter()
        .map(|p| serde_json::to_vec(p).map_or(usize::MAX, |v| v.len()))
        .fold(0usize, usize::saturating_add);
    if bytes > MAX_DB_PARAMS_BYTES {
        return Err(DbCode::Limit.into());
    }
    Ok(())
}

/// La forma della richiesta che il server controlla di nuovo (il figlio non
/// è fidato).
fn check_request(req: &DbRequest) -> Result<(), DbFail> {
    match req {
        DbRequest::Query {
            sql,
            params,
            max_rows,
        } => {
            if max_rows.is_some_and(|n| n == 0 || n as usize > MAX_DB_ROWS) {
                return Err(DbCode::InvalidRequest.into());
            }
            check_statement(sql, params)
        }
        DbRequest::Execute { sql, params } => check_statement(sql, params),
        DbRequest::Batch { statements } => {
            if statements.is_empty() {
                return Err(DbCode::InvalidRequest.into());
            }
            if statements.len() > MAX_DB_BATCH {
                return Err(DbCode::Limit.into());
            }
            statements
                .iter()
                .try_for_each(|s| check_statement(&s.sql, &s.params))
        }
        // MongoDB: collezione, oggetti, operatori vietati, documenti e byte.
        _ => mongo::check(req),
    }
}

/// Verbo, impronta e testo (da mascherare) dell'operazione, per registro e
/// audit.
fn summary(req: &DbRequest) -> (String, String, String) {
    match req {
        DbRequest::Query { sql, .. } | DbRequest::Execute { sql, .. } => {
            (audit::verb(sql), audit::fingerprint(sql), sql.clone())
        }
        DbRequest::Batch { statements } => {
            let sqls = statements.iter().map(|s| s.sql.as_str());
            (
                audit::batch_verb(sqls.clone()),
                audit::batch_fingerprint(sqls.clone()),
                sqls.collect::<Vec<_>>().join(";\n"),
            )
        }
        // MongoDB: la collezione come verbo, l'impronta di filtro e
        // modifica (o dei documenti); come testo il filtro in Extended JSON
        // (§22: mascherato e tagliato come l'SQL), nessuno per `insert`.
        DbRequest::Find {
            collection, filter, ..
        }
        | DbRequest::Count {
            collection, filter, ..
        }
        | DbRequest::Update {
            collection, filter, ..
        }
        | DbRequest::Delete {
            collection, filter, ..
        } => (
            collection.clone(),
            mongo::fingerprint(req),
            filter.to_string(),
        ),
        DbRequest::Insert { collection, .. } => {
            (collection.clone(), mongo::fingerprint(req), String::new())
        }
    }
}

fn param_count(req: &DbRequest) -> u32 {
    let n = match req {
        DbRequest::Query { params, .. } | DbRequest::Execute { params, .. } => params.len(),
        DbRequest::Batch { statements } => statements.iter().map(|s| s.params.len()).sum(),
        _ => 0,
    };
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Al più `max` byte di `text`, tagliato a un confine di carattere.
fn truncate_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// La password come compare nella stringa (percent-encoded), se c'è.
fn raw_password(value: &str) -> Option<&str> {
    let rest = value.split_once("://")?.1;
    let authority = rest.split(['/', '?']).next()?;
    let userinfo = authority.rsplit_once('@')?.0;
    userinfo.split_once(':').map(|(_, password)| password)
}

/// Il testo SQL per il registro: maschera dei testi, al più
/// `MAX_LOGGED_DB_SQL` byte.
fn logged_sql(text: &str, mask: &Mediator<'_>) -> Option<String> {
    (!text.is_empty()).then(|| truncate_bytes(&mask.mask_text(text), MAX_LOGGED_DB_SQL))
}

/// Solo per i test della difesa a valle del `batch` di PostgreSQL.
#[cfg(feature = "test-fixtures")]
pub use self::pg::bypass_transaction_keyword_check;

/// Solo per i test della difesa a valle di MySQL (`query` e `batch`).
#[cfg(feature = "test-fixtures")]
pub use self::mysql::bypass_mysql_keyword_check;

/// Solo per i test della difesa a valle di SQL Server.
#[cfg(feature = "test-fixtures")]
pub use self::mssql::bypass_mssql_keyword_check;

/// Un testo dei dati che coincide per intero con una credenziale della
/// corsa diventa `***`; ogni altro resta com'è (§20.3: mai sottostringhe nei
/// dati, che lo script può riscrivere nel database).
fn masked_cell(text: String, mask: &Mediator<'_>) -> String {
    if mask.is_secret(&text) {
        "***".to_string()
    } else {
        text
    }
}

/// Ogni testo di un valore (chiavi comprese) passato per [`masked_cell`].
fn mask_value(value: Value, mask: &Mediator<'_>) -> Value {
    match value {
        Value::String(text) => Value::String(masked_cell(text, mask)),
        Value::Array(items) => {
            Value::Array(items.into_iter().map(|v| mask_value(v, mask)).collect())
        }
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, v)| (masked_cell(key, mask), mask_value(v, mask)))
                .collect::<Map<String, Value>>(),
        ),
        other => other,
    }
}

impl DbMediator {
    pub fn new(mut ctx: DbRunContext) -> DbMediator {
        // Lo script nel `warn` del MongoDB del centralino.
        ctx.connect.script.clone_from(&ctx.script_id);
        DbMediator {
            ctx,
            states: Vec::new(),
            ops: 0,
            writes: 0,
            connects: 0,
            run_bytes: 0,
            pending: None,
        }
    }

    /// Operazioni arrivate al server in questa corsa.
    pub fn ops(&self) -> usize {
        self.ops
    }

    /// Scritture (con la voce d'audit scritta) in questa corsa.
    pub fn writes(&self) -> usize {
        self.writes
    }

    /// La voce del registro dell'operazione interrotta dallo scadere del
    /// passo (il futuro di [`DbMediator::handle`] è caduto), con `timeout`.
    pub(crate) fn interrupted(&mut self, mask: &Mediator<'_>) -> Option<ScriptDbRecord> {
        let (started, mut record, text) = self.pending.take()?;
        record.sql = logged_sql(&text, mask);
        record.error = Some(DbCode::Timeout.as_str().to_string());
        record.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        Some(record)
    }

    /// Media un messaggio `db` (§15.3): risultato mascherato per
    /// `db_reply`, o l'errore, e la voce del registro.
    pub(crate) async fn handle(
        &mut self,
        grant: &str,
        timeout_ms: u64,
        req: DbRequest,
        mask: &mut Mediator<'_>,
    ) -> (Result<Value, DbReplyError>, ScriptDbRecord) {
        let started = Instant::now();
        let (verb, sha, text) = summary(&req);
        let mut record = ScriptDbRecord {
            grant: grant.chars().take(MAX_GRANT_CHARS).collect(),
            engine: String::new(),
            op: req.op().to_string(),
            verb,
            sha,
            sql: logged_sql(&text, mask),
            params: param_count(&req),
            rows: None,
            affected: None,
            count: None,
            truncated: false,
            bytes: 0,
            duration_ms: 0,
            error: None,
            message: None,
        };
        self.pending = Some((started, record.clone(), text.clone()));
        let result = self
            .mediate(grant, timeout_ms, &req, mask, &mut record)
            .await;
        self.pending = None;
        // Di nuovo: alla prima operazione del permesso `state()` ha appena
        // aggiunto stringa, password e utente alla maschera (m1).
        record.sql = logged_sql(&text, mask);
        record.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        let reply = match result {
            Ok(value) => Ok(value),
            Err(fail) => {
                let message = match fail.code {
                    // `network` con un testo solo dai nostri (MongoDB senza
                    // primario fra gli host della stringa).
                    DbCode::Database
                    | DbCode::InvalidRequest
                    | DbCode::UnsupportedType
                    | DbCode::Network => fail.message.map(|m| {
                        mask.mask_text(&m)
                            .chars()
                            .take(MAX_DB_MESSAGE_CHARS)
                            .collect()
                    }),
                    _ => None,
                };
                let sqlstate = if fail.code == DbCode::Database {
                    fail.sqlstate
                } else {
                    None
                };
                record.error = Some(fail.code.as_str().to_string());
                record.message.clone_from(&message);
                Err(DbReplyError {
                    code: fail.code.as_str().to_string(),
                    message,
                    sqlstate,
                    index: fail.index,
                })
            }
        };
        (reply, record)
    }

    async fn mediate(
        &mut self,
        grant: &str,
        timeout_ms: u64,
        req: &DbRequest,
        mask: &mut Mediator<'_>,
        record: &mut ScriptDbRecord,
    ) -> Result<Value, DbFail> {
        // 1. Conteggio del server (il figlio non è fidato, P17 del pezzo 4b).
        self.ops += 1;
        if self.ops > MAX_SCRIPT_DB_OPS {
            return Err(DbCode::Limit.into());
        }
        // 2. Permesso e forma.
        let index = self
            .ctx
            .grants
            .iter()
            .position(|g| g.name == grant)
            .ok_or(DbCode::NotGranted)?;
        check_request(req)?;
        // 3. Tempo: `min(timeout_ms, rimasto − 100 ms)`, connessione compresa.
        let now = Instant::now();
        let left = self
            .ctx
            .deadline
            .saturating_duration_since(now)
            .saturating_sub(STEP_MARGIN);
        let time = Duration::from_millis(timeout_ms).min(left);
        if time.is_zero() {
            return Err(DbCode::Timeout.into());
        }
        let until = now + time;
        let outcome = tokio::time::timeout_at(
            tokio::time::Instant::from_std(until),
            self.perform(index, req, until, mask, record),
        )
        .await;
        let result = match outcome {
            Ok(result) => result,
            Err(_) => {
                // Annullamento sul server e chiusura: `close` lancia
                // l'annullamento in un task a parte, che non dipende dal
                // futuro del passo (può cadere subito dopo, I1 della
                // revisione). La prossima operazione riapre, contata.
                self.drop_conn(grant);
                return Err(DbCode::Timeout.into());
            }
        };
        let value = result.inspect_err(|fail| {
            if matches!(fail.code, DbCode::Network | DbCode::Timeout | DbCode::Tls) {
                self.drop_conn(grant);
            }
        })?;
        // 4. Maschera e byte (§19, §20.3).
        let value = mask_value(value, mask);
        let bytes = serde_json::to_vec(&value).map_or(usize::MAX, |v| v.len());
        if bytes > MAX_DB_RESPONSE_BYTES || self.run_bytes.saturating_add(bytes) > MAX_DB_RUN_BYTES
        {
            return Err(DbCode::TooLarge.into());
        }
        self.run_bytes += bytes;
        record.bytes = u32::try_from(bytes).unwrap_or(u32::MAX);
        Ok(value)
    }

    fn drop_conn(&mut self, grant: &str) {
        if let Some(state) = self.states.iter_mut().find(|s| s.name == grant)
            && let Some(mut conn) = state.conn.take()
        {
            conn.close();
        }
    }

    /// Il permesso `index` letto per la corsa: alla prima operazione segreto,
    /// maschera (P6), stringa, motore e host coperti; poi la stringa già
    /// letta.
    async fn state(&mut self, index: usize, mask: &mut Mediator<'_>) -> Result<usize, DbFail> {
        let grant = &self.ctx.grants[index];
        if let Some(found) = self.states.iter().position(|s| s.name == grant.name) {
            return Ok(found);
        }
        let secret = self
            .ctx
            .secrets
            .resolve(&grant.secret_id)
            .await
            .map_err(|()| DbFail::code(DbCode::SecretUnavailable))?;
        // La stringa intera nella maschera prima di ogni altra cosa.
        mask.add_masked(secret.value.clone());
        if secret.kind != SecretKind::Database {
            return Err(DbCode::InvalidSecret.into());
        }
        if let Some(raw) = raw_password(&secret.value) {
            mask.add_masked(Zeroizing::new(raw.to_string()));
        }
        let uri = uri::parse(&secret.value).map_err(|_| DbFail::code(DbCode::InvalidSecret))?;
        if let Some(password) = &uri.password {
            mask.add_masked(password.clone());
        }
        // L'utente solo nei testi: nei dati resta com'è (§20.3).
        if let Some(user) = &uri.username {
            mask.add_masked_in_text(Zeroizing::new(user.clone()));
        }
        if !db_hosts_covered(grant, &uri, &self.ctx.network) {
            return Err(DbCode::NotGranted.into());
        }
        self.states.push(GrantState {
            name: grant.name.clone(),
            uri,
            conn: None,
        });
        Ok(self.states.len() - 1)
    }

    async fn perform(
        &mut self,
        index: usize,
        req: &DbRequest,
        until: Instant,
        mask: &mut Mediator<'_>,
        record: &mut ScriptDbRecord,
    ) -> Result<Value, DbFail> {
        let at = self.state(index, mask).await?;
        let engine = self.states[at].uri.engine;
        record.engine = engine.as_str().to_string();
        if is_sql(req) == (engine == DbEngine::Mongodb) {
            return Err(DbCode::NotGranted.into());
        }
        if engine == DbEngine::Mysql {
            return self.perform_mysql(at, req, until, record).await;
        }
        if engine == DbEngine::Mssql {
            return self.perform_mssql(index, at, req, until, record).await;
        }
        if engine == DbEngine::Mongodb {
            return self.perform_mongo(index, at, req, until, record).await;
        }
        // Controllo delle transazioni e `query` che non è una lettura
        // rifiutati prima dell'apertura e dell'audit: nulla arriva al server.
        pg::refuse_transaction_control_in(req)?;
        if let DbRequest::Query { sql, .. } = req {
            pg::check_query(sql)?;
        }
        // Una connessione chiusa da noi (transazione rotta, controllo a
        // valle) non si riusa: la prossima apertura conta.
        if let Some(Conn::Pg(conn)) = &self.states[at].conn
            && conn.is_closed()
        {
            self.states[at].conn = None;
        }
        // Apertura alla prima operazione del permesso (o dopo una chiusura).
        if self.states[at].conn.is_none() {
            self.connects += 1;
            if self.connects > MAX_SCRIPT_DB_CONNECTS {
                return Err(DbCode::Limit.into());
            }
            let state = &self.states[at];
            let (host, port) = state
                .uri
                .hosts
                .first()
                .cloned()
                .ok_or(DbCode::InvalidSecret)?;
            let target = resolve_checked(&host, port, &self.ctx.connect).await?;
            let plan = target.tls_plan(state.uri.tls)?;
            let conn = PgConn::open(&target, &state.uri, plan, &self.ctx.connect, until).await?;
            self.states[at].conn = Some(Conn::Pg(conn));
        }
        let ctx = &self.ctx;
        let state = &mut self.states[at];
        let uri = &state.uri;
        let Some(Conn::Pg(conn)) = state.conn.as_mut() else {
            return Err(DbCode::Network.into());
        };
        conn.budget().reset();
        match req {
            DbRequest::Query {
                sql,
                params,
                max_rows,
            } => {
                let max_rows = max_rows.map_or(DEFAULT_DB_ROWS, |n| n as usize);
                let out = conn
                    .query(sql, params, max_rows, MAX_DB_RESPONSE_BYTES)
                    .await?;
                record.rows = u32::try_from(out.rows.len()).ok();
                record.truncated = out.truncated;
                Ok(json!({
                    "columns": out.columns,
                    "rows": out.rows,
                    "truncated": out.truncated,
                }))
            }
            DbRequest::Execute { sql, params } => {
                let (statement, converted) = conn.prepare(sql, params).await?;
                write_audit(ctx, &state.name, uri, req.op(), record).await?;
                self.writes += 1;
                let affected = conn.execute(&statement, &converted).await?;
                record.affected = i64::try_from(affected).ok();
                Ok(json!({ "affected": affected }))
            }
            DbRequest::Batch { statements } => {
                write_audit(ctx, &state.name, uri, req.op(), record).await?;
                self.writes += 1;
                let list: Vec<(&str, &[Value])> = statements
                    .iter()
                    .map(|s| (s.sql.as_str(), s.params.as_slice()))
                    .collect();
                let affected = conn.batch(&list).await?;
                record.affected = i64::try_from(affected.iter().sum::<u64>()).ok();
                Ok(json!({ "affected": affected }))
            }
            _ => Err(DbCode::NotGranted.into()),
        }
    }

    /// Un'operazione SQL su MySQL o MariaDB: apertura alla prima operazione
    /// del permesso (o dopo una chiusura), contata; audit prima di ogni
    /// scrittura.
    async fn perform_mysql(
        &mut self,
        at: usize,
        req: &DbRequest,
        until: Instant,
        record: &mut ScriptDbRecord,
    ) -> Result<Value, DbFail> {
        // Parole rifiutate prima dell'apertura e dell'audit: nulla arriva al
        // server.
        match req {
            DbRequest::Query { sql, .. } => mysql::check_query(sql)?,
            DbRequest::Execute { sql, .. } => mysql::check_statement(sql)?,
            DbRequest::Batch { statements } => {
                for (index, statement) in statements.iter().enumerate() {
                    mysql::check_statement(&statement.sql).map_err(|mut fail| {
                        fail.index = u32::try_from(index).ok();
                        fail
                    })?;
                }
            }
            _ => {}
        }
        // Chiusa dopo una transazione rimasta aperta: si riapre, contata.
        let open = matches!(&self.states[at].conn, Some(Conn::My(conn)) if conn.is_open());
        if !open {
            self.states[at].conn = None;
            self.connects += 1;
            if self.connects > MAX_SCRIPT_DB_CONNECTS {
                return Err(DbCode::Limit.into());
            }
            let state = &self.states[at];
            let (host, port) = state
                .uri
                .hosts
                .first()
                .cloned()
                .ok_or(DbCode::InvalidSecret)?;
            let target = resolve_checked(&host, port, &self.ctx.connect).await?;
            let plan = target.tls_plan(state.uri.tls)?;
            let conn = MyConn::open(&target, &state.uri, plan, &self.ctx.connect, until).await?;
            self.states[at].conn = Some(Conn::My(conn));
        }
        let ctx = &self.ctx;
        let state = &mut self.states[at];
        let uri = &state.uri;
        let Some(Conn::My(conn)) = state.conn.as_mut() else {
            return Err(DbCode::Network.into());
        };
        match req {
            DbRequest::Query {
                sql,
                params,
                max_rows,
            } => {
                let max_rows = max_rows.map_or(DEFAULT_DB_ROWS, |n| n as usize);
                let out = conn
                    .query(sql, params, max_rows, MAX_DB_RESPONSE_BYTES, until)
                    .await?;
                record.rows = u32::try_from(out.rows.len()).ok();
                record.truncated = out.truncated;
                Ok(json!({
                    "columns": out.columns,
                    "rows": out.rows,
                    "truncated": out.truncated,
                }))
            }
            DbRequest::Execute { sql, params } => {
                let (statement, converted) = conn.prepare(sql, params, until).await?;
                write_audit(ctx, &state.name, uri, req.op(), record).await?;
                self.writes += 1;
                let affected = conn.execute(&statement, converted).await?;
                record.affected = i64::try_from(affected).ok();
                Ok(json!({ "affected": affected }))
            }
            DbRequest::Batch { statements } => {
                let list: Vec<(&str, &[Value])> = statements
                    .iter()
                    .map(|s| (s.sql.as_str(), s.params.as_slice()))
                    .collect();
                write_audit(ctx, &state.name, uri, req.op(), record).await?;
                self.writes += 1;
                let affected = conn.batch(&list, until).await?;
                record.affected = i64::try_from(affected.iter().sum::<u64>()).ok();
                Ok(json!({ "affected": affected }))
            }
            _ => Err(DbCode::NotGranted.into()),
        }
    }

    /// Un'operazione SQL su SQL Server: parole controllate prima
    /// dell'apertura e dell'audit, apertura alla prima operazione del
    /// permesso (o dopo una chiusura), contata, con il reindirizzamento
    /// deciso sul permesso `grant_index`; audit prima di ogni scrittura.
    async fn perform_mssql(
        &mut self,
        grant_index: usize,
        at: usize,
        req: &DbRequest,
        until: Instant,
        record: &mut ScriptDbRecord,
    ) -> Result<Value, DbFail> {
        match req {
            DbRequest::Query { sql, .. } => mssql::check_query(sql)?,
            DbRequest::Execute { sql, .. } => mssql::check_statement(sql)?,
            DbRequest::Batch { statements } => {
                mssql::check_batch(statements.iter().map(|s| s.sql.as_str()))?;
            }
            _ => {}
        }
        let open = matches!(&self.states[at].conn, Some(Conn::Ms(conn)) if conn.is_open());
        if !open {
            self.states[at].conn = None;
            self.connects += 1;
            if self.connects > MAX_SCRIPT_DB_CONNECTS {
                return Err(DbCode::Limit.into());
            }
            let state = &self.states[at];
            let (host, port) = state
                .uri
                .hosts
                .first()
                .cloned()
                .ok_or(DbCode::InvalidSecret)?;
            let target = resolve_checked(&host, port, &self.ctx.connect).await?;
            let plan = target.tls_plan(state.uri.tls)?;
            let scope = RouteScope {
                grant: &self.ctx.grants[grant_index],
                network: &self.ctx.network,
            };
            let conn =
                MsConn::open(&target, &state.uri, plan, &self.ctx.connect, until, scope).await?;
            self.states[at].conn = Some(Conn::Ms(conn));
        }
        let ctx = &self.ctx;
        let state = &mut self.states[at];
        let uri = &state.uri;
        let Some(Conn::Ms(conn)) = state.conn.as_mut() else {
            return Err(DbCode::Network.into());
        };
        conn.budget().reset();
        match req {
            DbRequest::Query {
                sql,
                params,
                max_rows,
            } => {
                let max_rows = max_rows.map_or(DEFAULT_DB_ROWS, |n| n as usize);
                let out = conn
                    .query(sql, params, max_rows, MAX_DB_RESPONSE_BYTES)
                    .await?;
                record.rows = u32::try_from(out.rows.len()).ok();
                record.truncated = out.truncated;
                Ok(json!({
                    "columns": out.columns,
                    "rows": out.rows,
                    "truncated": out.truncated,
                }))
            }
            DbRequest::Execute { sql, params } => {
                conn.prepare(sql).await?;
                write_audit(ctx, &state.name, uri, req.op(), record).await?;
                self.writes += 1;
                let affected = conn.execute(sql, params).await?;
                record.affected = i64::try_from(affected).ok();
                Ok(json!({ "affected": affected }))
            }
            DbRequest::Batch { statements } => {
                let list: Vec<(&str, &[Value])> = statements
                    .iter()
                    .map(|s| (s.sql.as_str(), s.params.as_slice()))
                    .collect();
                write_audit(ctx, &state.name, uri, req.op(), record).await?;
                self.writes += 1;
                let affected = conn.batch(&list).await?;
                record.affected = i64::try_from(affected.iter().sum::<u64>()).ok();
                Ok(json!({ "affected": affected }))
            }
            _ => Err(DbCode::NotGranted.into()),
        }
    }
}

impl DbMediator {
    /// Un'operazione su MongoDB: forma e conversione in BSON prima
    /// dell'apertura e dell'audit; apertura alla prima operazione del
    /// permesso (o dopo una chiusura), contata, con gli host della stringa
    /// controllati e il piano TLS deciso qui e rifatto dal ponte per ogni
    /// membro; audit prima di ogni scrittura.
    async fn perform_mongo(
        &mut self,
        grant_index: usize,
        at: usize,
        req: &DbRequest,
        until: Instant,
        record: &mut ScriptDbRecord,
    ) -> Result<Value, DbFail> {
        let prepared = Prepared::of(req)?;
        let open = matches!(&self.states[at].conn, Some(Conn::Mongo(conn)) if conn.is_open());
        if !open {
            if let Some(mut conn) = self.states[at].conn.take() {
                conn.close();
            }
            self.connects += 1;
            if self.connects > MAX_SCRIPT_DB_CONNECTS {
                return Err(DbCode::Limit.into());
            }
            let state = &self.states[at];
            // Ogni host della stringa: una risoluzione, ogni indirizzo
            // ammesso; il TLS dalle ammissioni di tutti.
            let mut admissions = Vec::new();
            for (host, port) in &state.uri.hosts {
                let target = resolve_checked(host, *port, &self.ctx.connect).await?;
                admissions.extend_from_slice(target.admissions());
            }
            let plan = connect::tls_plan(state.uri.tls, &admissions)?;
            let bridge = Bridge::get_or_start(&self.ctx.bridge).await?;
            let run = BridgeRun {
                hosts: granted_pairs(&self.ctx.grants[grant_index], &self.ctx.network),
                tls: state.uri.tls,
                ctx: self.ctx.connect.clone(),
                budget: WireBudget::new(u64::try_from(MAX_DB_WIRE_BYTES).unwrap_or(u64::MAX)),
            };
            let conn = MongoConn::open(&state.uri, plan, &bridge, run)?;
            self.states[at].conn = Some(Conn::Mongo(conn));
        }
        let ctx = &self.ctx;
        let state = &mut self.states[at];
        let uri = &state.uri;
        let Some(Conn::Mongo(conn)) = state.conn.as_mut() else {
            return Err(DbCode::Network.into());
        };
        let result = match (req, prepared) {
            (
                DbRequest::Find {
                    collection,
                    skip,
                    limit,
                    ..
                },
                Prepared::Find {
                    filter,
                    projection,
                    sort,
                },
            ) => {
                let max_rows = limit.map_or(DEFAULT_DB_ROWS, |n| n as usize);
                conn.find(
                    collection,
                    filter,
                    projection,
                    sort,
                    *skip,
                    max_rows,
                    MAX_DB_RESPONSE_BYTES,
                    until,
                )
                .await
                .map(|(docs, truncated)| {
                    record.rows = u32::try_from(docs.len()).ok();
                    record.truncated = truncated;
                    json!({ "docs": docs, "truncated": truncated })
                })
            }
            (DbRequest::Count { collection, .. }, Prepared::Count { filter }) => {
                conn.count(collection, filter, until).await.map(|count| {
                    record.count = i64::try_from(count).ok();
                    json!({ "count": count })
                })
            }
            (DbRequest::Insert { collection, .. }, Prepared::Insert { documents }) => {
                write_audit(ctx, &state.name, uri, req.op(), record).await?;
                self.writes += 1;
                conn.insert(collection, documents, until).await.map(|ids| {
                    record.affected = i64::try_from(ids.len()).ok();
                    json!({ "inserted_ids": ids })
                })
            }
            (
                DbRequest::Update {
                    collection,
                    many,
                    upsert,
                    ..
                },
                Prepared::Update { filter, update },
            ) => {
                write_audit(ctx, &state.name, uri, req.op(), record).await?;
                self.writes += 1;
                conn.update(collection, filter, update, *many, *upsert, until)
                    .await
                    .map(|(matched, modified, upserted_id)| {
                        record.affected = i64::try_from(modified).ok();
                        json!({
                            "matched": matched,
                            "modified": modified,
                            "upserted_id": upserted_id,
                        })
                    })
            }
            (
                DbRequest::Delete {
                    collection, many, ..
                },
                Prepared::Delete { filter },
            ) => {
                write_audit(ctx, &state.name, uri, req.op(), record).await?;
                self.writes += 1;
                conn.delete(collection, filter, *many, until)
                    .await
                    .map(|deleted| {
                        record.affected = i64::try_from(deleted).ok();
                        json!({ "deleted": deleted })
                    })
            }
            _ => Err(DbCode::NotGranted.into()),
        };
        // Un membro non ammesso ha chiuso il client: la prossima
        // operazione riapre, contata.
        if result
            .as_ref()
            .is_err_and(|fail| fail.code == DbCode::NotGranted)
        {
            conn.close();
            state.conn = None;
        }
        result
    }
}

/// Le coppie host e porta che il ponte ammette per un permesso MongoDB: ogni
/// host del permesso con le porte delle sue regole `mongodb` nella rete
/// dello script (§13.1, §13.2).
fn granted_pairs(grant: &DatabaseGrant, network: &[NetworkGrant]) -> Vec<(String, u16)> {
    let mut pairs = Vec::new();
    for host in &grant.hosts {
        for rule in network {
            if rule.scheme == Scheme::Mongodb && same_host(&rule.host, host) {
                let pair = (
                    host.clone(),
                    rule.port.unwrap_or(rule.scheme.default_port()),
                );
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
            }
        }
    }
    pairs
}

/// La voce d'audit di una scrittura (§21), prima di eseguirla: non scritta
/// → `audit` e la scrittura non parte.
async fn write_audit(
    ctx: &DbRunContext,
    grant: &str,
    uri: &DbUri,
    op: &str,
    record: &ScriptDbRecord,
) -> Result<(), DbFail> {
    let (host, port) = uri.hosts.first().cloned().unwrap_or_default();
    let subject = audit::subject(
        &ctx.script_name,
        grant,
        AuditTarget {
            engine: uri.engine.as_str(),
            host: &host,
            port,
            database: uri.database.as_deref().unwrap_or(""),
        },
        AuditWrite {
            op,
            verb: &record.verb,
            sha: &record.sha,
        },
        &ctx.origin.audit_text(),
    );
    ctx.audit
        .record(&ctx.tenant, &audit::user(&ctx.script_id), &subject)
        .await
        .map_err(|()| DbFail::code(DbCode::Audit))
}

impl Drop for DbMediator {
    fn drop(&mut self) {
        for state in &mut self.states {
            if let Some(mut conn) = state.conn.take() {
                conn.close();
            }
        }
    }
}
