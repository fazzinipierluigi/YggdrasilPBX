//! Libreria dello script (§12.2): `log`, `http`, `exec`, `db`, `HttpError`,
//! `ExecError`, `DbError`. Nient'altro: niente `fetch`, `require`,
//! `process`, `console`.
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
//!
//! `db` (§16 della spec dei database) ha le funzioni SQL `query`, `execute`,
//! `batch` e quelle MongoDB `find`, `count`, `insert`, `update`, `delete`,
//! sincrone allo stesso modo: la cornice `db` e l'attesa del `db_reply` con
//! lo stesso `id`. Il primo argomento è il nome del permesso. Argomenti di
//! tipo sbagliato lanciano `DbError` `invalid_request` senza cornice; oltre
//! `max_db` operazioni (conteggio in Rust) `limit`. Il risultato è congelato
//! in profondità (P7 del piano): righe, documenti, liste e valori annidati.

use std::cell::RefCell;
use std::rc::Rc;

use rquickjs::{Ctx, Function, Object};

use crate::api::Api;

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
  const nativeDb = natives.db;
  const isArray = Array.isArray;
  const isInteger = Number.isInteger;
  const isFinite = Number.isFinite;
  const maxNumber = Number.MAX_VALUE;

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

  class DbError extends Error {
    constructor(code, message, sqlstate, index) {
      const text = "operazione sul database non riuscita: " + code;
      super(message !== undefined && message !== null ? text + ": " + message : text);
      this.name = "DbError";
      this.code = code;
      this.sqlstate = sqlstate !== undefined ? sqlstate : null;
      this.index = index !== undefined ? index : null;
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

  // --- `db` (§16 della spec dei database) ---------------------------------
  // Solo comodità, come `request`: tipi controllati qui, intervalli e forma
  // in Rust, tutto il resto nel server.
  const dbInvalid = () => new DbError("invalid_request");
  const isPlain = (v) => v !== null && typeof v === "object" && !isArray(v);
  const text = (v) => {
    if (typeof v !== "string") throw dbInvalid();
    return v;
  };
  const object = (v) => {
    if (!isPlain(v)) throw dbInvalid();
    return v;
  };
  const params = (v) => {
    if (!isSet(v)) return [];
    if (!isArray(v)) throw dbInvalid();
    return v;
  };
  const optionsOf = (v) => {
    if (!isSet(v)) return {};
    if (!isPlain(v)) throw dbInvalid();
    return v;
  };
  const whole = (v) => {
    if (!isSet(v)) return undefined;
    if (!isInteger(v)) throw dbInvalid();
    return v;
  };
  const flag = (v) => {
    if (!isSet(v)) return false;
    if (typeof v !== "boolean") throw dbInvalid();
    return v;
  };
  const deepFreeze = (v) => {
    if (v !== null && typeof v === "object") {
      const names = keys(v);
      for (let i = 0; i < names.length; i++) deepFreeze(v[names[i]]);
      freeze(v);
    }
    return v;
  };
  // `NaN` e `±Infinity` nei valori diventano `null` (come `JSON.stringify`);
  // un `timeout_ms` infinito vale il tempo rimasto, come in `http`: arriva a
  // Rust come il più grande `f64` finito, che Rust taglia al tempo rimasto.
  const call = (name, options, req) => {
    text(name);
    let timeout = isSet(options.timeout_ms) ? options.timeout_ms : null;
    if (timeout !== null && (typeof timeout !== "number" || !(timeout >= 0))) {
      throw dbInvalid();
    }
    if (timeout !== null && !isFinite(timeout)) timeout = maxNumber;
    let request;
    try {
      request = stringify({ grant: name, timeout_ms: timeout, req });
    } catch (e) {
      throw dbInvalid();
    }
    const reply = parse(nativeDb(request));
    const err = reply.err;
    if (isSet(err)) throw new DbError(err.code, err.message, err.sqlstate, err.index);
    return deepFreeze(reply.ok);
  };
  const query = (name, sql, list, options) => {
    const o = optionsOf(options);
    return call(name, o, {
      op: "query", sql: text(sql), params: params(list), max_rows: whole(o.max_rows),
    });
  };
  const execute = (name, sql, list, options) =>
    call(name, optionsOf(options), { op: "execute", sql: text(sql), params: params(list) });
  const batch = (name, list, options) => {
    if (!isArray(list)) throw dbInvalid();
    const statements = [];
    for (let i = 0; i < list.length; i++) {
      const s = object(list[i]);
      statements[i] = { sql: text(s.sql), params: params(s.params) };
    }
    return call(name, optionsOf(options), { op: "batch", statements });
  };
  const find = (name, collection, filter, options) => {
    const o = optionsOf(options);
    return call(name, o, {
      op: "find",
      collection: text(collection),
      filter: object(filter),
      projection: isSet(o.projection) ? object(o.projection) : undefined,
      sort: isSet(o.sort) ? object(o.sort) : undefined,
      skip: whole(o.skip),
      limit: whole(o.limit),
    });
  };
  const count = (name, collection, filter, options) => call(name, optionsOf(options), {
    op: "count", collection: text(collection), filter: object(filter),
  });
  const insert = (name, collection, documents, options) => {
    const list = isArray(documents) ? documents : [documents];
    const docs = [];
    for (let i = 0; i < list.length; i++) docs[i] = object(list[i]);
    return call(name, optionsOf(options), {
      op: "insert", collection: text(collection), documents: docs,
    });
  };
  const update = (name, collection, filter, change, options) => {
    const o = optionsOf(options);
    return call(name, o, {
      op: "update",
      collection: text(collection),
      filter: object(filter),
      update: object(change),
      many: flag(o.many),
      upsert: flag(o.upsert),
    });
  };
  const remove = (name, collection, filter, options) => {
    const o = optionsOf(options);
    return call(name, o, {
      op: "delete", collection: text(collection), filter: object(filter), many: flag(o.many),
    });
  };

  const constant = (name, value) => defineProperty(g, name, {
    value, writable: false, enumerable: false, configurable: false,
  });
  constant("HttpError", HttpError);
  constant("ExecError", ExecError);
  constant("DbError", DbError);
  constant("log", freeze({
    info: (text) => { nativeLog("info", toText(text)); },
    warn: (text) => { nativeLog("warn", toText(text)); },
  }));
  constant("http", freeze({ request }));
  constant("exec", freeze({ run }));
  constant("db", freeze({
    query, execute, batch, find, count, insert, update, delete: remove,
  }));
})"#;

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
    let db_api = Rc::clone(&api);
    natives.set(
        "db",
        Function::new(ctx.clone(), move |request: String| -> String {
            db_api.borrow_mut().db(&request)
        })?,
    )?;
    let setup = crate::js::eval_raw(ctx, PRELUDE, c"muspell", 0)?;
    let setup = setup.into_function().ok_or(rquickjs::Error::Unknown)?;
    setup.call::<_, ()>((natives,))
}
