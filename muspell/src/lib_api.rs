//! Libreria dello script (§12.2): `log`, `http`, `exec`, `HttpError`,
//! `ExecError`. Nient'altro: niente `fetch`, `require`, `process`, `console`.
//!
//! La parte JavaScript ([`PRELUDE`]) gira prima del codice dello script e
//! cattura alcune funzioni di base (`JSON.parse`, `JSON.stringify`,
//! `Object.freeze`, …), così sostituirle dopo non cambia il prelude. Non è
//! una barriera: lo script può ancora cambiare i prototipi (`Array.prototype`,
//! `String.prototype`, l'iteratore degli array) e quindi il comportamento del
//! prelude **per sé stesso**. Nessuna garanzia dipende da qui: i conteggi
//! (`max_http`, righe e lunghezza dei `log`) li tiene Rust, la richiesta arriva
//! a Rust come JSON controllato con `deny_unknown_fields`, e il server valida
//! ogni richiesta (permessi, limiti, URL, credenziali) come se venisse da un
//! nemico. Le funzioni native arrivano al prelude come argomento e non
//! finiscono mai fra i globali.
//!
//! `http.request` è sincrona: `muspell` scrive la cornice `http` e resta in
//! lettura fino all'`http_reply` con lo stesso `id` (§9.3). Le credenziali sono
//! solo nomi: il valore non entra mai nel processo (§15.2, §31.2).
//!
//! `exec.run(nome, args, { stdin })` è sincrona allo stesso modo (§16.4): la
//! cornice `exec` e l'attesa dell'`exec_reply` con lo stesso `id`. Una
//! chiamata con `nome` non testo, `args` non array di testi o `stdin` non
//! testo lancia `ExecError` `args` senza messaggio al server; oltre
//! `max_exec` cornici (conteggio in Rust) `limit`, sempre senza messaggio.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use rquickjs::{Ctx, Function, Object};
use serde::Deserialize;
use yggdrasil_sandbox::proto::{ChildMsg, Init, LogLevel, ServerMsg};

use crate::EXIT_PROTOCOL;
use crate::io::{self, IoError};

/// Caratteri al più di una riga di `log`.
pub const MAX_LOG_CHARS: usize = 500;

/// Valutata come script con il nome di file `muspell`: restituisce la
/// funzione che riceve le native e definisce i globali (non scrivibili, non
/// configurabili, oggetti congelati).
pub const PRELUDE: &str = r#"(function (natives) {
  "use strict";
  const g = globalThis;
  const freeze = Object.freeze;
  const keys = Object.keys;
  const create = Object.create;
  const defineProperty = Object.defineProperty;
  const stringify = JSON.stringify;
  const parse = JSON.parse;
  const toText = String;
  const nativeLog = natives.log;
  const nativeHttp = natives.http;
  const nativeExec = natives.exec;
  const isArray = Array.isArray;

  class HttpError extends Error {
    constructor(code) {
      super("richiesta HTTP non riuscita: " + code);
      this.name = "HttpError";
      this.code = code;
    }
  }
  class ExecError extends Error {
    constructor(code) {
      super("programma non eseguito: " + code);
      this.name = "ExecError";
      this.code = code;
    }
  }

  const invalid = () => new HttpError("invalid_request");
  const isSet = (v) => v !== undefined && v !== null;

  // Solo comodità: normalizza le opzioni nella forma che Rust si aspetta.
  // `push`, `toLowerCase`, `toUpperCase` e gli iteratori sono quelli dei
  // prototipi, che lo script può aver cambiato: i controlli veri sono in
  // Rust (forma e conteggi) e nel server (tutto il resto).
  const request = (options) => {
    if (options === null || typeof options !== "object") throw invalid();
    const method = isSet(options.method) ? options.method : "GET";
    const url = options.url;
    if (typeof method !== "string" || typeof url !== "string") throw invalid();
    const headers = [];
    let contentType = false;
    const given = options.headers;
    if (isSet(given)) {
      if (typeof given !== "object") throw invalid();
      for (const name of keys(given)) {
        const text = toText(name);
        headers.push([text, toText(given[name])]);
        if (text.toLowerCase() === "content-type") contentType = true;
      }
    }
    let body = null;
    if (isSet(options.body)) {
      if (typeof options.body === "string") {
        body = options.body;
      } else if (typeof options.body === "object") {
        body = stringify(options.body);
        if (!contentType) headers.push(["Content-Type", "application/json"]);
      } else {
        throw invalid();
      }
    }
    const credential = isSet(options.credential) ? options.credential : null;
    if (credential !== null && typeof credential !== "string") throw invalid();
    const timeout = isSet(options.timeout_ms) ? options.timeout_ms : null;
    if (timeout !== null && (typeof timeout !== "number" || !(timeout >= 0))) throw invalid();
    const reply = parse(nativeHttp(stringify({
      method: method.toUpperCase(), url, headers, body, credential, timeout_ms: timeout,
    })));
    if (isSet(reply.err)) throw new HttpError(reply.err);
    const received = create(null);
    for (const pair of reply.headers) {
      const name = pair[0].toLowerCase();
      received[name] = name in received ? received[name] + ", " + pair[1] : pair[1];
    }
    const text = reply.body;
    return freeze({
      status: reply.status,
      headers: freeze(received),
      body: text,
      json: () => parse(text),
    });
  };

  // Solo comodità, come `request`: la forma la ricontrolla Rust.
  const run = (name, args, options) => {
    const bad = () => new ExecError("args");
    if (typeof name !== "string" || !isArray(args)) throw bad();
    const list = [];
    for (let i = 0; i < args.length; i++) {
      if (typeof args[i] !== "string") throw bad();
      list[i] = args[i];
    }
    let stdin = null;
    if (isSet(options)) {
      if (typeof options !== "object") throw bad();
      if (isSet(options.stdin)) {
        if (typeof options.stdin !== "string") throw bad();
        stdin = options.stdin;
      }
    }
    const reply = parse(nativeExec(stringify({ name, args: list, stdin })));
    if (isSet(reply.err)) throw new ExecError(reply.err);
    return freeze({
      exit: reply.exit,
      signal: reply.signal,
      stdout: reply.stdout,
      stderr: reply.stderr,
      timed_out: reply.timed_out,
      truncated: reply.truncated,
    });
  };

  const constant = (name, value) => defineProperty(g, name, {
    value, writable: false, enumerable: false, configurable: false,
  });
  constant("HttpError", HttpError);
  constant("ExecError", ExecError);
  constant("log", freeze({
    info: (text) => { nativeLog("info", toText(text)); },
    warn: (text) => { nativeLog("warn", toText(text)); },
  }));
  constant("http", freeze({ request }));
  constant("exec", freeze({ run }));
})"#;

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

    fn log(&mut self, level: &str, text: &str) {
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
    fn http(&mut self, request: &str) -> String {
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
    fn exec(&mut self, request: &str) -> String {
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

/// Valuta il prelude e gli passa le native.
pub fn install<'js>(ctx: &Ctx<'js>, api: Api) -> rquickjs::Result<()> {
    let api = Rc::new(RefCell::new(api));
    let natives = Object::new(ctx.clone())?;
    let log_api = Rc::clone(&api);
    natives.set(
        "log",
        Function::new(ctx.clone(), move |level: String, text: String| {
            log_api.borrow_mut().log(&level, &text);
        })?,
    )?;
    let http_api = Rc::clone(&api);
    natives.set(
        "http",
        Function::new(ctx.clone(), move |request: String| -> String {
            http_api.borrow_mut().http(&request)
        })?,
    )?;
    let exec_api = Rc::clone(&api);
    natives.set(
        "exec",
        Function::new(ctx.clone(), move |request: String| -> String {
            exec_api.borrow_mut().exec(&request)
        })?,
    )?;
    let setup = crate::js::eval_raw(ctx, PRELUDE, c"muspell", 0)?;
    let setup = setup.into_function().ok_or(rquickjs::Error::Unknown)?;
    setup.call::<_, ()>((natives,))
}
