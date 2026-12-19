//! Stato comune delle native di `log`, `http` ed `exec` (§12.3), lo stesso
//! per JavaScript ([`crate::lib_api`]) e Python: i conteggi (`max_http`,
//! `max_exec`, righe e lunghezza dei `log`), il controllo della forma delle
//! richieste con `deny_unknown_fields` e l'attesa sincrona della risposta con
//! lo stesso `id`. Il prelude di ciascun linguaggio è solo comodità: ogni
//! garanzia sta qui e nel server.

use std::time::Instant;

use serde::Deserialize;
use yggdrasil_sandbox::proto::{ChildMsg, Init, LogLevel, ServerMsg};

use crate::EXIT_PROTOCOL;
use crate::io::{self, IoError};

/// Caratteri al più di una riga di `log`.
pub const MAX_LOG_CHARS: usize = 500;

/// Stato delle native per una corsa.
pub struct Api {
    max_http: u32,
    http_sent: u32,
    max_exec: u32,
    exec_sent: u32,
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
        let remaining = u64::try_from(
            self.deadline
                .saturating_duration_since(Instant::now())
                .as_millis(),
        )
        .unwrap_or(u64::MAX);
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

/// Esito fallito di `http` o `exec`.
enum HttpFailure {
    /// `HttpError.code` o `ExecError.code` per lo script.
    Code(&'static str),
    /// Server sparito o fuori protocollo: `muspell` esce.
    Io,
}
