//! Stato comune delle native di `log`, `http`, `exec` e `db` (§12.3), lo
//! stesso per JavaScript ([`crate::lib_api`]) e Python: i conteggi
//! (`max_http`, `max_exec`, `max_db`, righe e lunghezza dei `log`), il
//! controllo della forma delle richieste con `deny_unknown_fields` e l'attesa
//! sincrona della risposta con lo stesso `id`. Il prelude di ciascun
//! linguaggio è solo comodità: ogni garanzia sta qui e nel server.

use std::time::Instant;

use serde::Deserialize;
use yggdrasil_sandbox::proto::{ChildMsg, DbRequest, Init, LogLevel, ServerMsg};

use crate::EXIT_PROTOCOL;
use crate::io::{self, IoError};

/// Caratteri al più di una riga di `log`.
pub const MAX_LOG_CHARS: usize = 500;

/// Tempo predefinito di un'operazione `db` in millisecondi (§19 della spec
/// dei database, `DEFAULT_DB_TIMEOUT_MS`).
pub const DEFAULT_DB_TIMEOUT_MS: u64 = 5000;

/// Margine tolto al tempo rimasto del passo per un'operazione `db` (§19).
pub const DB_TIMEOUT_MARGIN_MS: u64 = 100;

/// Righe al più di `query` e documenti al più di `find` (`MAX_DB_ROWS`).
pub const MAX_DB_ROWS: u32 = 1000;

/// Enunciati al più di un `batch` (`MAX_DB_BATCH`).
pub const MAX_DB_BATCH: usize = 16;

/// Stato delle native per una corsa.
pub struct Api {
    max_http: u32,
    http_sent: u32,
    max_exec: u32,
    exec_sent: u32,
    max_db: u32,
    db_sent: u32,
    next_id: u32,
    max_log_lines: u32,
    log_lines: u32,
    note_sent: bool,
    /// Fine del tempo del passo (senza il margine dell'interruzione).
    deadline: Instant,
}

impl Api {
    pub fn new(init: &Init, deadline: Instant) -> Self {
        Api {
            max_http: init.limits.max_http,
            http_sent: 0,
            max_exec: init.limits.max_exec,
            exec_sent: 0,
            max_db: init.limits.max_db,
            db_sent: 0,
            next_id: 1,
            max_log_lines: init.limits.max_log_lines,
            log_lines: 0,
            note_sent: false,
            deadline,
        }
    }

    pub fn log(&mut self, level: &str, text: &str) {
        let level = if level == "warn" {
            LogLevel::Warn
        } else {
            LogLevel::Info
        };
        let msg = if self.log_lines < self.max_log_lines {
            self.log_lines += 1;
            ChildMsg::Log {
                level,
                text: text.chars().take(MAX_LOG_CHARS).collect(),
            }
        } else if !self.note_sent {
            self.note_sent = true;
            ChildMsg::Log {
                level: LogLevel::Warn,
                text: format!(
                    "altre righe di log ignorate: al più {} righe per corsa",
                    self.max_log_lines
                ),
            }
        } else {
            return;
        };
        if io::send(&msg).is_err() {
            std::process::exit(EXIT_PROTOCOL);
        }
    }

    /// Richiesta normalizzata dal prelude → risposta per il prelude (JSON con
    /// `status`, `headers`, `body` oppure `err`).
    pub fn http(&mut self, request: &str) -> String {
        match self.exchange(request) {
            Ok(reply) => reply,
            Err(HttpFailure::Code(code)) => serde_json::json!({ "err": code }).to_string(),
            Err(HttpFailure::Io) => std::process::exit(EXIT_PROTOCOL),
        }
    }

    fn exchange(&mut self, request: &str) -> Result<String, HttpFailure> {
        let req: Request =
            serde_json::from_str(request).map_err(|_| HttpFailure::Code("invalid_request"))?;
        if self.http_sent >= self.max_http {
            return Err(HttpFailure::Code("limit"));
        }
        let remaining = self.remaining_ms();
        if remaining == 0 {
            return Err(HttpFailure::Code("timeout"));
        }
        let timeout_ms = match req.timeout_ms {
            // `as` satura: un numero enorme diventa u64::MAX, poi il minimo.
            Some(ms) => (ms as u64).min(remaining),
            None => remaining,
        };
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.http_sent += 1;
        let msg = ChildMsg::Http {
            id,
            method: req.method,
            url: req.url,
            headers: req.headers,
            body: req.body,
            credential: req.credential,
            timeout_ms,
        };
        match io::send(&msg) {
            Ok(()) => {}
            Err(IoError::TooLarge) => return Err(HttpFailure::Code("too_large")),
            Err(_) => return Err(HttpFailure::Io),
        }
        match io::recv() {
            Ok(ServerMsg::HttpReply {
                id: reply_id,
                ok,
                err,
            }) if reply_id == id => match (ok, err) {
                (Some(r), None) => Ok(serde_json::json!({
                    "status": r.status,
                    "headers": r.headers,
                    "body": r.body,
                })
                .to_string()),
                (None, Some(e)) => Ok(serde_json::json!({ "err": e.code }).to_string()),
                _ => Err(HttpFailure::Io),
            },
            _ => Err(HttpFailure::Io),
        }
    }
}

impl Api {
    /// Millisecondi che restano del tempo del passo.
    fn remaining_ms(&self) -> u64 {
        u64::try_from(
            self.deadline
                .saturating_duration_since(Instant::now())
                .as_millis(),
        )
        .unwrap_or(u64::MAX)
    }

    /// Operazione `db` normalizzata dal prelude (`grant`, `timeout_ms`,
    /// `req`) → risposta per il prelude: `{"ok": risultato}` oppure
    /// `{"err": {"code", "message"?, "sqlstate"?, "index"?}}`.
    pub fn db(&mut self, request: &str) -> String {
        match self.db_exchange(request) {
            Ok(reply) => reply,
            Err(HttpFailure::Code(code)) => {
                serde_json::json!({ "err": { "code": code } }).to_string()
            }
            Err(HttpFailure::Io) => std::process::exit(EXIT_PROTOCOL),
        }
    }

    fn db_exchange(&mut self, request: &str) -> Result<String, HttpFailure> {
        let call: DbCall =
            serde_json::from_str(request).map_err(|_| HttpFailure::Code("invalid_request"))?;
        db_shape(&call).map_err(HttpFailure::Code)?;
        if self.db_sent >= self.max_db {
            return Err(HttpFailure::Code("limit"));
        }
        // Al più il tempo rimasto meno 100 ms: il server deve poter
        // rispondere `timeout` prima che il passo finisca.
        let budget = self.remaining_ms().saturating_sub(DB_TIMEOUT_MARGIN_MS);
        if budget == 0 {
            return Err(HttpFailure::Code("timeout"));
        }
        let timeout_ms = match call.timeout_ms {
            // `as` satura: un numero enorme diventa u64::MAX, poi il minimo.
            Some(ms) => (ms as u64).min(budget),
            None => DEFAULT_DB_TIMEOUT_MS.min(budget),
        };
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.db_sent += 1;
        let msg = ChildMsg::Db {
            id,
            grant: call.grant,
            timeout_ms,
            req: call.req,
        };
        match io::send(&msg) {
            Ok(()) => {}
            // Oltre 1 MiB: SQL, parametri o documenti oltre ogni limite.
            Err(IoError::TooLarge) => return Err(HttpFailure::Code("limit")),
            Err(_) => return Err(HttpFailure::Io),
        }
        match io::recv() {
            Ok(ServerMsg::DbReply {
                id: reply_id,
                ok,
                err,
            }) if reply_id == id => match (ok, err) {
                (Some(ok), None) => Ok(serde_json::json!({ "ok": ok }).to_string()),
                (None, Some(e)) => Ok(serde_json::json!({
                    "err": {
                        "code": e.code,
                        "message": e.message,
                        "sqlstate": e.sqlstate,
                        "index": e.index,
                    }
                })
                .to_string()),
                _ => Err(HttpFailure::Io),
            },
            _ => Err(HttpFailure::Io),
        }
    }
}

/// Forma che i tipi non dicono (§16, §19, §20.1 della spec dei database):
/// `timeout_ms` non negativo, `max_rows` e `limit` fra 1 e 1000, almeno un
/// enunciato in `batch`, almeno un documento in `insert`, collezione non
/// vuota (altrimenti `invalid_request`); oltre 16 enunciati in `batch`
/// `limit`. Gli altri limiti (testo, parametri, documenti) li applica il
/// server.
fn db_shape(call: &DbCall) -> Result<(), &'static str> {
    if call.timeout_ms.is_some_and(|ms| ms.is_nan() || ms < 0.0) {
        return Err("invalid_request");
    }
    if let DbRequest::Batch { statements } = &call.req
        && statements.len() > MAX_DB_BATCH
    {
        return Err("limit");
    }
    if db_shape_ok(call) {
        Ok(())
    } else {
        Err("invalid_request")
    }
}

fn db_shape_ok(call: &DbCall) -> bool {
    let rows_ok = |rows: Option<u32>| rows.is_none_or(|n| (1..=MAX_DB_ROWS).contains(&n));
    match &call.req {
        DbRequest::Query { max_rows, .. } => rows_ok(*max_rows),
        DbRequest::Execute { .. } => true,
        DbRequest::Batch { statements } => !statements.is_empty(),
        DbRequest::Find {
            collection, limit, ..
        } => !collection.is_empty() && rows_ok(*limit),
        DbRequest::Insert {
            collection,
            documents,
        } => !collection.is_empty() && !documents.is_empty(),
        DbRequest::Count { collection, .. }
        | DbRequest::Update { collection, .. }
        | DbRequest::Delete { collection, .. } => !collection.is_empty(),
    }
}

/// Operazione `db` come la prepara il prelude.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DbCall {
    grant: String,
    timeout_ms: Option<f64>,
    req: DbRequest,
}

impl Api {
    /// Richiesta `exec` normalizzata dal prelude → risposta per il prelude
    /// (JSON con i sei campi del risultato oppure `err`).
    pub fn exec(&mut self, request: &str) -> String {
        match self.exec_exchange(request) {
            Ok(reply) => reply,
            Err(HttpFailure::Code(code)) => serde_json::json!({ "err": code }).to_string(),
            Err(HttpFailure::Io) => std::process::exit(EXIT_PROTOCOL),
        }
    }

    fn exec_exchange(&mut self, request: &str) -> Result<String, HttpFailure> {
        let req: ExecRequest =
            serde_json::from_str(request).map_err(|_| HttpFailure::Code("args"))?;
        if self.exec_sent >= self.max_exec {
            return Err(HttpFailure::Code("limit"));
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.exec_sent += 1;
        let msg = ChildMsg::Exec {
            id,
            grant: req.name,
            args: req.args,
            stdin: req.stdin,
        };
        match io::send(&msg) {
            Ok(()) => {}
            // Oltre 1 MiB: argomenti o `stdin` oltre ogni limite del server.
            Err(IoError::TooLarge) => return Err(HttpFailure::Code("limit")),
            Err(_) => return Err(HttpFailure::Io),
        }
        match io::recv() {
            Ok(ServerMsg::ExecReply {
                id: reply_id,
                ok,
                err,
            }) if reply_id == id => match (ok, err) {
                (Some(r), None) => Ok(serde_json::json!({
                    "exit": r.exit,
                    "signal": r.signal,
                    "stdout": r.stdout,
                    "stderr": r.stderr,
                    "timed_out": r.timed_out,
                    "truncated": r.truncated,
                })
                .to_string()),
                (None, Some(e)) => Ok(serde_json::json!({ "err": e.code }).to_string()),
                _ => Err(HttpFailure::Io),
            },
            _ => Err(HttpFailure::Io),
        }
    }
}

/// Richiesta `exec` come la prepara il prelude.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecRequest {
    name: String,
    args: Vec<String>,
    stdin: Option<String>,
}

/// Richiesta come la prepara il prelude.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    credential: Option<String>,
    timeout_ms: Option<f64>,
}

/// Esito fallito di `http`, `exec` o `db`.
enum HttpFailure {
    /// `HttpError.code`, `ExecError.code` o `DbError.code` per lo script.
    Code(&'static str),
    /// Server sparito o fuori protocollo: `muspell` esce.
    Io,
}
