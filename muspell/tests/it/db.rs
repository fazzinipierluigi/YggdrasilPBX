//! Database degli script nel protocollo 2 (Fase 5, pezzo 6, spec
//! `2026-12-19-phase5-db-design.md` §15, §16, §20). Il Task 2 fissa la
//! versione: un `init` della versione 1 si rifiuta con l'errore `sandbox`, e
//! una cornice `db_reply` che nessuno ha chiesto è un errore di protocollo.
//! Il Task 3 porta la libreria `db` e `DbError` nei due linguaggi: ogni test
//! della libreria gira in JavaScript e in Python con lo stesso server finto
//! e si aspetta le stesse cornici e lo stesso esito.

use std::io::Write;

use serde_json::{Value, json};
use yggdrasil_sandbox::frame;
use yggdrasil_sandbox::proto::{
    ChildMsg, DbReplyError, DbRequest, DbStatement, ErrorKind, Init, Language, Mode, ServerMsg,
};

use crate::{Child, assert_ready, init, show, spawn};

/// Codice d'uscita di `muspell` per un protocollo violato.
const EXIT_PROTOCOL: i32 = 4;

/// Manda una cornice qualunque (anche di un'altra versione del protocollo).
fn send_raw(child: &mut Child, value: &serde_json::Value) {
    let bytes = frame::encode(value).expect("cornice");
    let stdin = child.stdin.as_mut().expect("stdin aperto");
    stdin.write_all(&bytes).expect("scrittura");
    stdin.flush().expect("flush");
}

fn assert_sandbox_error(msgs: &[ChildMsg]) {
    assert!(
        matches!(
            msgs,
            [ChildMsg::Error {
                kind: ErrorKind::Sandbox,
                ..
            }]
        ),
        "{}",
        show(msgs)
    );
}

#[test]
fn init_v1_is_rejected() {
    // Forma della versione 2 con `v` 1.
    let mut old = init(Mode::Run, "function main() { return {}; }");
    old.v = 1;
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(old.clone()));
    let msgs = child.recv_all();
    let exit = child.finish();
    assert_sandbox_error(&msgs);
    assert_eq!(exit.code, Some(EXIT_PROTOCOL), "{exit:?}");

    // `init` come lo manda un server della versione 1: senza `db_grants` né
    // `limits.max_db`.
    let mut value = serde_json::to_value(ServerMsg::Init(old)).expect("json");
    value.as_object_mut().expect("oggetto").remove("db_grants");
    value["limits"]
        .as_object_mut()
        .expect("oggetto")
        .remove("max_db");
    let mut child = spawn(&["run"]);
    send_raw(&mut child, &value);
    let msgs = child.recv_all();
    let exit = child.finish();
    assert_sandbox_error(&msgs);
    assert_eq!(exit.code, Some(EXIT_PROTOCOL), "{exit:?}");
}

/// Una cornice `db_reply` al posto della risposta `http` è un protocollo
/// violato.
#[test]
fn unexpected_db_reply_is_protocol_error() {
    let code = r#"function main() {
      http.request({ url: "https://crm.example.com/" });
      return {};
    }"#;
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init(Mode::Run, code)));
    crate::assert_ready(child.recv().as_ref());
    let Some(ChildMsg::Http { id, .. }) = child.recv() else {
        panic!("atteso http");
    };
    child.send(&ServerMsg::DbReply {
        id,
        ok: None,
        err: Some(DbReplyError {
            code: "not_granted".to_owned(),
            message: None,
            sqlstate: None,
            index: None,
        }),
    });
    let msgs = child.recv_all();
    let exit = child.finish();
    assert!(msgs.is_empty(), "{}", show(&msgs));
    assert_eq!(exit.code, Some(EXIT_PROTOCOL), "{exit:?}");
}

// --- Libreria `db` (Task 3) ------------------------------------------------

/// Linguaggio dello script: ogni test della libreria gira in entrambi.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    Js,
    Py,
}

const LANGS: [Lang; 2] = [Lang::Js, Lang::Py];

/// Codice per linguaggio.
fn pick<'a>(lang: Lang, js: &'a str, py: &'a str) -> &'a str {
    match lang {
        Lang::Js => js,
        Lang::Py => py,
    }
}

/// Processo avviato con il permesso `crm` e `tweak` su `init`, dopo `ready`.
fn db_child(lang: Lang, code: &str, outputs: &[&str], tweak: impl FnOnce(&mut Init)) -> Child {
    let mut init = init(Mode::Run, code);
    if lang == Lang::Py {
        init.language = Language::Python;
    }
    init.outputs = outputs.iter().map(|s| (*s).to_owned()).collect();
    init.db_grants = vec!["crm".to_owned()];
    tweak(&mut init);
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init));
    assert_ready(child.recv().as_ref());
    child
}

/// Campi della prossima cornice, che dev'essere `db`.
fn expect_db(child: &mut Child, lang: Lang) -> (u32, String, u64, DbRequest) {
    match child.recv() {
        Some(ChildMsg::Db {
            id,
            grant,
            timeout_ms,
            req,
        }) => (id, grant, timeout_ms, req),
        other => panic!("{lang:?}: atteso db: {}", show(other.as_slice())),
    }
}

fn reply_ok(child: &mut Child, id: u32, ok: Value) {
    child.send(&ServerMsg::DbReply {
        id,
        ok: Some(ok),
        err: None,
    });
}

fn reply_err(child: &mut Child, id: u32, err: DbReplyError) {
    child.send(&ServerMsg::DbReply {
        id,
        ok: None,
        err: Some(err),
    });
}

fn db_err(code: &str) -> DbReplyError {
    DbReplyError {
        code: code.to_owned(),
        message: None,
        sqlstate: None,
        index: None,
    }
}

/// Messaggi fino all'uscita, che dev'essere 0, senza altre cornici `db`.
fn db_finish(mut child: Child, lang: Lang) -> Vec<ChildMsg> {
    let mut msgs = Vec::new();
    while let Some(msg) = child.recv() {
        assert!(
            !matches!(msg, ChildMsg::Db { .. }),
            "{lang:?}: cornice db inattesa"
        );
        msgs.push(msg);
    }
    let exit = child.finish();
    assert_eq!(
        (exit.code, exit.signal),
        (Some(0), None),
        "{lang:?}: {exit:?} {}",
        show(&msgs)
    );
    msgs
}

/// Variabile `r` del risultato.
fn result_r(msgs: &[ChildMsg], lang: Lang) -> String {
    match msgs.last() {
        Some(ChildMsg::Result { vars, .. }) => vars.get("r").cloned().unwrap_or_default(),
        _ => panic!("{lang:?}: atteso result: {}", show(msgs)),
    }
}

/// Native di una funzione della libreria Python, cercate nelle chiusure.
const NATIVES_OF: &str = r#"
def natives_of(f, seen=None):
    seen = set() if seen is None else seen
    out = []
    if id(f) in seen:
        return out
    seen.add(id(f))
    for c in (getattr(f, "__closure__", None) or ()):
        x = c.cell_contents
        if type(x).__name__ == "builtin_function_or_method" and getattr(x, "__name__", None) in ("log", "http", "exec", "db"):
            out.append(x)
        elif type(x).__name__ == "function":
            out += natives_of(x, seen)
    return out
"#;

#[test]
fn db_query_frame_shape() {
    let js = r#"function main() {
      const r = db.query("crm", "SELECT id FROM clienti WHERE a = $1", [1, "a", null], { max_rows: 1 });
      db.query("crm", "SELECT 2", undefined, { timeout_ms: 300 });
      const e = db.execute("crm", "DELETE FROM t", []);
      const b = db.batch("crm", [{ sql: "INSERT 1", params: [1] }, { sql: "INSERT 2" }]);
      return { vars: { r: [r.rows.length, r.rows[0].id, r.columns[0].name, r.columns[0].type,
        r.truncated ? "si" : "no", e.affected, b.affected.join("+")].join(",") } };
    }"#;
    let py = r#"
def main(v):
    r = db.query("crm", "SELECT id FROM clienti WHERE a = $1", [1, "a", None], max_rows=1)
    db.query("crm", "SELECT 2", timeout_ms=300)
    e = db.execute("crm", "DELETE FROM t", [])
    b = db.batch("crm", [{"sql": "INSERT 1", "params": [1]}, {"sql": "INSERT 2"}])
    out = [len(r.rows), r.rows[0]["id"], r.columns[0]["name"], r.columns[0]["type"],
           "si" if r.truncated else "no", e.affected, "+".join(str(n) for n in b.affected)]
    return {"vars": {"r": ",".join(str(x) for x in out)}}
"#;
    for lang in LANGS {
        let mut child = db_child(lang, pick(lang, js, py), &["r"], |_| {});
        let (id1, grant, timeout_ms, req) = expect_db(&mut child, lang);
        assert_eq!(grant, "crm", "{lang:?}");
        assert_eq!(req.op(), "query", "{lang:?}");
        assert_eq!(
            req,
            DbRequest::Query {
                sql: "SELECT id FROM clienti WHERE a = $1".to_owned(),
                params: vec![json!(1), json!("a"), Value::Null],
                max_rows: Some(1),
            },
            "{lang:?}"
        );
        // Predefinito 5000, al più il tempo rimasto (4900) meno 100 ms.
        assert!(
            timeout_ms > 0 && timeout_ms <= 4800,
            "{lang:?}: {timeout_ms}"
        );
        reply_ok(
            &mut child,
            id1,
            json!({ "columns": [{ "name": "id", "type": "int" }], "rows": [{ "id": 7 }], "truncated": true }),
        );

        let (id2, _, timeout_ms, req) = expect_db(&mut child, lang);
        assert_ne!(id2, id1);
        assert_eq!(timeout_ms, 300, "{lang:?}");
        assert_eq!(
            req,
            DbRequest::Query {
                sql: "SELECT 2".to_owned(),
                params: Vec::new(),
                max_rows: None,
            },
            "{lang:?}"
        );
        reply_ok(
            &mut child,
            id2,
            json!({ "columns": [], "rows": [], "truncated": false }),
        );

        let (id, _, _, req) = expect_db(&mut child, lang);
        assert_eq!(
            req,
            DbRequest::Execute {
                sql: "DELETE FROM t".to_owned(),
                params: Vec::new(),
            },
            "{lang:?}"
        );
        reply_ok(&mut child, id, json!({ "affected": 3 }));

        let (id, _, _, req) = expect_db(&mut child, lang);
        assert_eq!(
            req,
            DbRequest::Batch {
                statements: vec![
                    DbStatement {
                        sql: "INSERT 1".to_owned(),
                        params: vec![json!(1)],
                    },
                    DbStatement {
                        sql: "INSERT 2".to_owned(),
                        params: Vec::new(),
                    },
                ],
            },
            "{lang:?}"
        );
        reply_ok(&mut child, id, json!({ "affected": [1, 2] }));

        let msgs = db_finish(child, lang);
        assert_eq!(result_r(&msgs, lang), "1,7,id,int,si,3,1+2", "{lang:?}");
    }
}

#[test]
fn db_mongo_frames_shape() {
    let js = r#"function main() {
      const f = db.find("crm", "clienti", { telefono: "1" }, { projection: { nome: 1 }, limit: 1 });
      const c = db.count("crm", "clienti", {});
      const u = db.update("crm", "clienti", { _id: f.docs[0]._id }, { $set: { x: 1 } });
      const i = db.insert("crm", "clienti", { nome: "a" });
      db.insert("crm", "clienti", [{ nome: "b" }, { nome: "c" }]);
      const d = db.delete("crm", "clienti", { nome: "b" }, { many: true });
      db.update("crm", "clienti", {}, { $inc: { n: 1 } }, { many: true, upsert: true });
      db.find("crm", "clienti", {}, { sort: { nome: -1 }, skip: 2 });
      return { vars: { r: [f.docs.length, f.truncated ? "si" : "no", c.count, u.matched, u.modified,
        i.inserted_ids.length, d.deleted].join(",") } };
    }"#;
    let py = r#"
def main(v):
    f = db.find("crm", "clienti", {"telefono": "1"}, projection={"nome": 1}, limit=1)
    c = db.count("crm", "clienti", {})
    u = db.update("crm", "clienti", {"_id": f.docs[0]["_id"]}, {"$set": {"x": 1}})
    i = db.insert("crm", "clienti", {"nome": "a"})
    db.insert("crm", "clienti", [{"nome": "b"}, {"nome": "c"}])
    d = db.delete("crm", "clienti", {"nome": "b"}, many=True)
    db.update("crm", "clienti", {}, {"$inc": {"n": 1}}, many=True, upsert=True)
    db.find("crm", "clienti", {}, sort={"nome": -1}, skip=2)
    out = [len(f.docs), "si" if f.truncated else "no", c.count, u.matched, u.modified,
           len(i.inserted_ids), d.deleted]
    return {"vars": {"r": ",".join(str(x) for x in out)}}
"#;
    let oid = json!({ "$oid": "6566a1b2c3d4e5f601234567" });
    let coll = || "clienti".to_owned();
    for lang in LANGS {
        let mut child = db_child(lang, pick(lang, js, py), &["r"], |_| {});
        let expected = [
            (
                DbRequest::Find {
                    collection: coll(),
                    filter: json!({ "telefono": "1" }),
                    projection: Some(json!({ "nome": 1 })),
                    sort: None,
                    skip: None,
                    limit: Some(1),
                },
                json!({ "docs": [{ "_id": oid, "nome": "x" }], "truncated": false }),
            ),
            (
                DbRequest::Count {
                    collection: coll(),
                    filter: json!({}),
                },
                json!({ "count": 5 }),
            ),
            (
                DbRequest::Update {
                    collection: coll(),
                    filter: json!({ "_id": oid }),
                    update: json!({ "$set": { "x": 1 } }),
                    many: false,
                    upsert: false,
                },
                json!({ "matched": 1, "modified": 1, "upserted_id": null }),
            ),
            (
                DbRequest::Insert {
                    collection: coll(),
                    documents: vec![json!({ "nome": "a" })],
                },
                json!({ "inserted_ids": [oid] }),
            ),
            (
                DbRequest::Insert {
                    collection: coll(),
                    documents: vec![json!({ "nome": "b" }), json!({ "nome": "c" })],
                },
                json!({ "inserted_ids": [oid, oid] }),
            ),
            (
                DbRequest::Delete {
                    collection: coll(),
                    filter: json!({ "nome": "b" }),
                    many: true,
                },
                json!({ "deleted": 1 }),
            ),
            (
                DbRequest::Update {
                    collection: coll(),
                    filter: json!({}),
                    update: json!({ "$inc": { "n": 1 } }),
                    many: true,
                    upsert: true,
                },
                json!({ "matched": 0, "modified": 0, "upserted_id": oid }),
            ),
            (
                DbRequest::Find {
                    collection: coll(),
                    filter: json!({}),
                    projection: None,
                    sort: Some(json!({ "nome": -1 })),
                    skip: Some(2),
                    limit: None,
                },
                json!({ "docs": [], "truncated": false }),
            ),
        ];
        for (want, reply) in expected {
            let (id, grant, _, req) = expect_db(&mut child, lang);
            assert_eq!(grant, "crm", "{lang:?}");
            assert_eq!(req, want, "{lang:?}");
            reply_ok(&mut child, id, reply);
        }
        let msgs = db_finish(child, lang);
        assert_eq!(result_r(&msgs, lang), "1,no,5,1,1,1,1", "{lang:?}");
    }
}

#[test]
fn db_bad_args_no_frame() {
    let js = r#"function main() {
      const calls = [
        () => db.query(1, "SELECT 1"),
        () => db.query("crm", 5),
        () => db.query("crm", "SELECT 1", "x"),
        () => db.query("crm", "SELECT 1", [], { max_rows: 0 }),
        () => db.query("crm", "SELECT 1", [], { max_rows: 1001 }),
        () => db.query("crm", "SELECT 1", [], { max_rows: 1.5 }),
        () => db.query("crm", "SELECT 1", [], { timeout_ms: -1 }),
        () => db.query("crm", "SELECT 1", [], { timeout_ms: NaN }),
        () => db.batch("crm", []),
        () => db.batch("crm", [{ sql: 1 }]),
        () => db.find("crm", "", {}),
        () => db.find("crm", "c", [1]),
        () => db.find("crm", "c", {}, { limit: 0 }),
        () => db.insert("crm", "c", []),
        () => db.insert("crm", "c", [1]),
        () => db.update("crm", "c", {}, { $set: {} }, { many: "si" }),
        () => db.count("crm", "c", null),
        () => db.query("crm", "SELECT $1", [10n]),
      ];
      const codes = calls.map((f) => {
        try { f(); return "eseguito"; } catch (e) { return (e instanceof DbError ? "si" : "no") + ":" + e.code; }
      });
      return { vars: { r: codes.join(",") } };
    }"#;
    let py = r#"
def main(v):
    calls = [
        lambda: db.query(1, "SELECT 1"),
        lambda: db.query("crm", 5),
        lambda: db.query("crm", "SELECT 1", "x"),
        lambda: db.query("crm", "SELECT 1", [], max_rows=0),
        lambda: db.query("crm", "SELECT 1", [], max_rows=1001),
        lambda: db.query("crm", "SELECT 1", [], max_rows=1.5),
        lambda: db.query("crm", "SELECT 1", [], timeout_ms=-1),
        lambda: db.query("crm", "SELECT 1", [], timeout_ms=float("nan")),
        lambda: db.batch("crm", []),
        lambda: db.batch("crm", [{"sql": 1}]),
        lambda: db.find("crm", "", {}),
        lambda: db.find("crm", "c", [1]),
        lambda: db.find("crm", "c", {}, limit=0),
        lambda: db.insert("crm", "c", []),
        lambda: db.insert("crm", "c", [1]),
        lambda: db.update("crm", "c", {}, {"$set": {}}, many="si"),
        lambda: db.count("crm", "c", None),
        lambda: db.query("crm", "SELECT $1", [object()]),
    ]
    codes = []
    for f in calls:
        try:
            f()
            codes.append("eseguito")
        except DbError as e:
            codes.append(("si" if isinstance(e, DbError) else "no") + ":" + e.code)
        except Exception as e:
            codes.append("no:" + type(e).__name__)
    return {"vars": {"r": ",".join(codes)}}
"#;
    for lang in LANGS {
        let child = db_child(lang, pick(lang, js, py), &["r"], |_| {});
        let msgs = db_finish(child, lang);
        let count = 18;
        assert_eq!(
            result_r(&msgs, lang),
            vec!["si:invalid_request"; count].join(","),
            "{lang:?}"
        );
    }
}

/// Oltre 16 enunciati in `batch`: `limit` senza cornice (§20.1).
#[test]
fn db_batch_over_16_is_limit() {
    let js = r#"function main() {
      const list = [];
      for (let i = 0; i < 17; i++) list.push({ sql: "INSERT 1" });
      try { db.batch("crm", list); return { vars: { r: "eseguito" } }; }
      catch (e) { return { vars: { r: (e instanceof DbError ? "si" : "no") + ":" + e.code } }; }
    }"#;
    let py = r#"
def main(v):
    try:
        db.batch("crm", [{"sql": "INSERT 1"}] * 17)
        return {"vars": {"r": "eseguito"}}
    except DbError as e:
        return {"vars": {"r": "si:" + e.code}}
"#;
    for lang in LANGS {
        let child = db_child(lang, pick(lang, js, py), &["r"], |_| {});
        let msgs = db_finish(child, lang);
        assert_eq!(result_r(&msgs, lang), "si:limit", "{lang:?}");
    }
}

/// Un `timeout_ms` infinito (o oltre `f64` in Python) vale il tempo rimasto
/// meno 100 ms, come in `http` (`python_http_non_finite_numbers`).
#[test]
fn db_non_finite_timeout_is_remaining_time() {
    let js = r#"function main() {
      db.query("crm", "SELECT 1", [], { timeout_ms: Infinity });
      db.query("crm", "SELECT 1", [], { timeout_ms: 1e308 });
      return {};
    }"#;
    let py = r#"
def main(v):
    db.query("crm", "SELECT 1", [], timeout_ms=float("inf"))
    db.query("crm", "SELECT 1", [], timeout_ms=10**400)
    return {}
"#;
    for lang in LANGS {
        let mut child = db_child(lang, pick(lang, js, py), &[], |_| {});
        for _ in 0..2 {
            let (id, _, timeout_ms, _) = expect_db(&mut child, lang);
            assert!(
                timeout_ms > 0 && timeout_ms <= 4800,
                "{lang:?}: {timeout_ms}"
            );
            reply_ok(
                &mut child,
                id,
                json!({ "columns": [], "rows": [], "truncated": false }),
            );
        }
        let msgs = db_finish(child, lang);
        assert!(
            matches!(msgs.last(), Some(ChildMsg::Result { .. })),
            "{lang:?}: {}",
            show(&msgs)
        );
    }
}

#[test]
fn db_limit_counted_in_rust() {
    // JavaScript: le native non si raggiungono e `db` non si ridefinisce.
    let js = r#"function main() {
      "use strict";
      const out = [];
      for (let i = 0; i < 21; i++) {
        try { db.execute("crm", "UPDATE t SET n = n + 1"); out.push("ok"); } catch (e) { out.push(e.code); }
      }
      try { globalThis.db = { execute: () => ({}) }; out.push("ridefinito"); } catch (e) { out.push(e.name); }
      try { db.execute = () => ({}); out.push("ridefinito"); } catch (e) { out.push(e.name); }
      try { db.execute("crm", "x"); out.push("ok"); } catch (e) { out.push(e.code); }
      return { vars: { r: out.slice(19).join(",") } };
    }"#;
    // Python: una libreria nuova sulle stesse native e la nativa chiamata
    // direttamente trovano lo stesso conteggio.
    let py = format!(
        r#"{NATIVES_OF}
def main(v):
    out = []
    for i in range(21):
        try:
            db.execute("crm", "UPDATE t SET n = n + 1")
            out.append("ok")
        except DbError as e:
            out.append(e.code)
    natives = (natives_of(log.info)[0], natives_of(http.request)[0], natives_of(exec.run)[0], natives_of(db.execute)[0])
    sys = {reach}
    fresh = {{}}
    sys.modules["_muspell_prelude"].install(natives, fresh)
    try:
        fresh["db"].execute("crm", "x")
        out.append("ok")
    except fresh["DbError"] as e:
        out.append(e.code)
    out.append(natives[3]('{{"grant":"crm","timeout_ms":null,"req":{{"op":"execute","sql":"x","params":[]}}}}'))
    return {{"vars": {{"r": ",".join(out[19:])}}}}
"#,
        reach = crate::python::REACH_SYS
    );
    for lang in LANGS {
        let mut child = db_child(lang, pick(lang, js, &py), &["r"], |init| {
            init.limits.max_db = 20;
        });
        for _ in 0..20 {
            let (id, _, _, _) = expect_db(&mut child, lang);
            reply_ok(&mut child, id, json!({ "affected": 1 }));
        }
        let msgs = db_finish(child, lang);
        let want = match lang {
            Lang::Js => "ok,limit,TypeError,TypeError,limit",
            Lang::Py => r#"ok,limit,limit,{"err":{"code":"limit"}}"#,
        };
        assert_eq!(result_r(&msgs, lang), want, "{lang:?}");
    }
}

#[test]
fn db_error_fields() {
    let js = r#"function main() {
      const out = [];
      const describe = (e) => [e instanceof DbError ? "si" : "no", e.name, e.code, e.message,
        e.sqlstate === null ? "-" : e.sqlstate, e.index === null ? "-" : String(e.index),
        String(e) === "DbError: " + e.message ? "uguale" : "diverso"].join("|");
      try { db.batch("crm", [{ sql: "INSERT 1" }, { sql: "INSERT 2" }]); } catch (e) { out.push(describe(e)); }
      try { db.query("crm", "SELECT 1"); } catch (e) { out.push(describe(e)); }
      return { vars: { r: out.join("\n") } };
    }"#;
    let py = r#"
def describe(e):
    return "|".join([
        "si" if isinstance(e, DbError) else "no", type(e).__name__, e.code, str(e),
        "-" if e.sqlstate is None else e.sqlstate, "-" if e.index is None else str(e.index),
        "uguale" if e.message == str(e) else "diverso",
    ])

def main(v):
    out = []
    try:
        db.batch("crm", [{"sql": "INSERT 1"}, {"sql": "INSERT 2"}])
    except DbError as e:
        out.append(describe(e))
    try:
        db.query("crm", "SELECT 1")
    except DbError as e:
        out.append(describe(e))
    return {"vars": {"r": "\n".join(out)}}
"#;
    for lang in LANGS {
        let mut child = db_child(lang, pick(lang, js, py), &["r"], |_| {});
        let (id, _, _, _) = expect_db(&mut child, lang);
        reply_err(
            &mut child,
            id,
            DbReplyError {
                code: "database".to_owned(),
                message: Some("duplicate key value".to_owned()),
                sqlstate: Some("23505".to_owned()),
                index: Some(1),
            },
        );
        let (id, _, _, _) = expect_db(&mut child, lang);
        reply_err(&mut child, id, db_err("timeout"));
        let msgs = db_finish(child, lang);
        assert_eq!(
            result_r(&msgs, lang),
            "si|DbError|database|operazione sul database non riuscita: database: duplicate key value|23505|1|uguale\n\
             si|DbError|timeout|operazione sul database non riuscita: timeout|-|-|uguale",
            "{lang:?}"
        );
    }
}

#[test]
fn db_results_are_read_only() {
    let js = r#"function main() {
      "use strict";
      const r = db.query("crm", "SELECT 1");
      const out = [];
      const attempt = (f) => { try { f(); out.push("scritto"); } catch (e) { out.push(e.name); } };
      attempt(() => { r.rows[0].x = 2; });
      attempt(() => { r.rows.push({}); });
      attempt(() => { r.rows[0].j.k.push(3); });
      attempt(() => { r.columns[0].name = "y"; });
      attempt(() => { r.nuovo = 1; });
      out.push(r.rows[0].x, String(r.rows[0].j.k.length));
      return { vars: { r: out.join(",") } };
    }"#;
    let py = r#"
def main(v):
    r = db.query("crm", "SELECT 1")
    e = db.execute("crm", "UPDATE t SET x = 1")
    out = []
    def attempt(f):
        try:
            f()
            out.append("scritto")
        except Exception as x:
            out.append(type(x).__name__)
    attempt(lambda: setattr(r, "rows", []))
    attempt(lambda: delattr(r, "rows"))
    attempt(lambda: setattr(r, "nuovo", 1))
    attempt(lambda: r.affected)
    out += [repr(r), repr(e), r.rows[0]["x"]]
    return {"vars": {"r": ",".join(out)}}
"#;
    let rows = json!({
        "columns": [{ "name": "x", "type": "text" }, { "name": "j", "type": "json" }],
        "rows": [{ "x": "riga-segreta", "j": { "k": [1, 2] } }],
        "truncated": false,
    });
    for lang in LANGS {
        let mut child = db_child(lang, pick(lang, js, py), &["r"], |_| {});
        let (id, _, _, _) = expect_db(&mut child, lang);
        reply_ok(&mut child, id, rows.clone());
        if lang == Lang::Py {
            let (id, _, _, _) = expect_db(&mut child, lang);
            reply_ok(&mut child, id, json!({ "affected": 3 }));
        }
        let msgs = db_finish(child, lang);
        let want = match lang {
            Lang::Js => "TypeError,TypeError,TypeError,TypeError,TypeError,riga-segreta,2",
            Lang::Py => {
                "AttributeError,AttributeError,AttributeError,AttributeError,\
                 DbResult(rows=1),DbResult(affected=3),riga-segreta"
            }
        };
        assert_eq!(result_r(&msgs, lang), want, "{lang:?}");
    }
}

#[test]
fn db_json_conversions() {
    let js = r#"function main() {
      const r = db.query("crm", "SELECT * FROM t", [NaN, Infinity, 2 ** 53, { a: [null, true] }, "è"]);
      const row = r.rows[0];
      const t = [typeof row.big === "string" ? "testo" : "?", row.big, row.n === null ? "null" : "?",
        String(row.o.a[1].b), String(row.f)];
      db.find("crm", "c", { _id: row.id });
      return { vars: { r: t.join(",") } };
    }"#;
    let py = r#"
def main(v):
    r = db.query("crm", "SELECT * FROM t", [float("nan"), float("inf"), 2 ** 53, {"a": (None, True)}, "è"])
    row = r.rows[0]
    t = ["testo" if type(row["big"]) is str else "?", row["big"], "null" if row["n"] is None else "?",
         str(row["o"]["a"][1]["b"]), str(row["f"])]
    db.find("crm", "c", {"_id": row["id"]})
    return {"vars": {"r": ",".join(t)}}
"#;
    let oid = json!({ "$oid": "6566a1b2c3d4e5f601234567" });
    for lang in LANGS {
        let mut child = db_child(lang, pick(lang, js, py), &["r"], |_| {});
        let (id, _, _, req) = expect_db(&mut child, lang);
        assert_eq!(
            req,
            DbRequest::Query {
                sql: "SELECT * FROM t".to_owned(),
                params: vec![
                    Value::Null,
                    Value::Null,
                    json!(9_007_199_254_740_992_u64),
                    json!({ "a": [null, true] }),
                    json!("è"),
                ],
                max_rows: None,
            },
            "{lang:?}"
        );
        reply_ok(
            &mut child,
            id,
            json!({
                "columns": [],
                "rows": [{
                    "big": "9007199254740993",
                    "n": null,
                    "o": { "a": [1, { "b": 2 }] },
                    "id": oid,
                    "f": 1.5,
                }],
                "truncated": false,
            }),
        );
        let (id, _, _, req) = expect_db(&mut child, lang);
        assert_eq!(
            req,
            DbRequest::Find {
                collection: "c".to_owned(),
                filter: json!({ "_id": oid }),
                projection: None,
                sort: None,
                skip: None,
                limit: None,
            },
            "{lang:?}"
        );
        reply_ok(&mut child, id, json!({ "docs": [], "truncated": false }));
        let msgs = db_finish(child, lang);
        assert_eq!(
            result_r(&msgs, lang),
            "testo,9007199254740993,null,2,1.5",
            "{lang:?}"
        );
    }
}

#[test]
fn db_uncaught_error_is_script_error() {
    let js = r#"function main() {
      db.query("crm", "SELECT 1");
      return {};
    }"#;
    let py = "def main(v):\n    db.query(\"crm\", \"SELECT 1\")\n    return {}\n";
    for lang in LANGS {
        let mut child = db_child(lang, pick(lang, js, py), &[], |_| {});
        let (id, _, _, _) = expect_db(&mut child, lang);
        reply_err(
            &mut child,
            id,
            DbReplyError {
                code: "database".to_owned(),
                message: Some("errore di sintassi".to_owned()),
                sqlstate: Some("42601".to_owned()),
                index: None,
            },
        );
        let msgs = db_finish(child, lang);
        match msgs.last() {
            Some(ChildMsg::Error { kind, message, .. }) => {
                assert_eq!(*kind, ErrorKind::Exception, "{lang:?}");
                assert!(message.contains("DbError"), "{lang:?}: {message}");
                assert!(
                    message.contains(
                        "operazione sul database non riuscita: database: errore di sintassi"
                    ),
                    "{lang:?}: {message}"
                );
            }
            _ => panic!("{lang:?}: atteso error: {}", show(&msgs)),
        }
    }
}
