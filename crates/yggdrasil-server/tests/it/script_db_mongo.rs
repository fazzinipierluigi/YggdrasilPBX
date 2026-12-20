//! Database degli script su MongoDB e ponte SOCKS5, con `muspell` vero
//! (Task 10 del piano dei database).
//!
//! L'istanza viene dal pool `packaging/dev/db-pool.sh`: MongoDB 5.0.6 in
//! replica set `rs0` di un membro annunciato come `localhost:<porta>`, con
//! autenticazione (alcuni test usano invece un finto `mongod` ostile su
//! TCP). Ogni test crea un utente proprio nel database di prova
//! (così le password si scelgono) e lo cancella alla fine. I nomi di prova
//! (`localhost`, `db.yggdrasil.test`) li risolve la politica dei test verso
//! `127.0.0.1`: nessuna risoluzione vera. Senza docker i test falliscono.

use crate::config_v1::capture_logs;
use crate::script_port::{NoDbAudit, data_dir, muspell, probed};

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use mongodb::Client;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use yggdrasil_heimdall::ports::{
    ScriptFailure, ScriptOrigin, ScriptOutcome, ScriptPort, ScriptRun, SecretPort,
};
use yggdrasil_heimdall::scripts::{Script, code_sha256};
use yggdrasil_server::flows::script_port::{ScriptSource, ServerScripts};
use yggdrasil_server::scripts::ScriptsShared;
use yggdrasil_server::scripts::db::ScriptDbNetwork;
use yggdrasil_server::scripts::db::audit::DbAuditSink;
use yggdrasil_server::scripts::db::bridge::{Bridge, BridgeRun, BridgeSlot};
use yggdrasil_server::scripts::db::connect::{ConnectCtx, DbCode, HostAddrs, WireBudget};
use yggdrasil_server::scripts::db::own_mongo;
use yggdrasil_server::scripts::db::uri::TlsWant;
use yggdrasil_server::scripts::exec::ExecApprovalSource;
use yggdrasil_server::webhooks::WebhooksShared;
use yggdrasil_server::webhooks::net::DestinationPolicy;
use yggdrasil_telephony::security::Cidr;
use yggdrasil_testkit::db::{DbServer, TLS_NAME, TestEngine};
use yggdrasil_vault::{SecretKind, SecretValue};
use yggdrasil_wire::scripts::{ApprovalStatus, DatabaseGrant, Language, NetworkGrant, Scheme};
use zeroize::Zeroizing;

const GRANT: &str = "crm";
const SECRET_ID: &str = "6760a1b2c3d4e5f6071829b1";
const SECRET_ID_2: &str = "6760a1b2c3d4e5f6071829b2";
const STEP: Duration = Duration::from_secs(10);
/// Il nome con cui il replica set del pool annuncia il suo membro.
const MEMBER: &str = "localhost";
const CONTAINER: &str = "yggdrasil-test-db-mongo";

// -------------------------------------------------------------- database ----

/// Percent-encoding dei caratteri fuori da `A-Za-z0-9-._~`.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Un database di prova con un utente proprio (`readWrite` sul database) e
/// un client di amministrazione diretto.
struct Mo {
    server: DbServer,
    user: String,
    password: String,
    admin: Client,
}

impl Mo {
    async fn new() -> Mo {
        Mo::with_password("Pw-semplice-7c21").await
    }

    async fn with_password(password: &str) -> Mo {
        let server = DbServer::get(TestEngine::Mongo);
        let admin = Client::with_uri_str(format!(
            "mongodb://{}:{}@127.0.0.1:{}/?authSource=admin&directConnection=true",
            server.user(),
            encode(server.password()),
            server.port()
        ))
        .await
        .unwrap();
        let tail: String = server
            .database()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let user = format!("u{}", &tail[tail.len().saturating_sub(20)..]);
        admin
            .database(server.database())
            .run_command(doc! {
                "createUser": &user,
                "pwd": password,
                "roles": [{ "role": "readWrite", "db": server.database() }],
            })
            .await
            .unwrap();
        Mo {
            server,
            user,
            password: password.to_string(),
            admin,
        }
    }

    fn db(&self) -> &str {
        self.server.database()
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    fn coll(&self, name: &str) -> mongodb::Collection<Document> {
        self.admin.database(self.db()).collection(name)
    }

    async fn count(&self, name: &str, filter: Document) -> u64 {
        self.coll(name).count_documents(filter).await.unwrap()
    }

    /// La stringa verso `host` (porta del pool) con le opzioni `options`.
    fn uri(&self, host: &str, options: &str) -> String {
        format!(
            "mongodb://{}:{}@{host}:{}/{}?authSource={}&{options}",
            self.user,
            encode(&self.password),
            self.port(),
            self.db(),
            self.db()
        )
    }

    /// Operazioni in corso sul namespace `<database>.<collezione>`.
    async fn running(&self, collection: &str) -> usize {
        let reply = self
            .admin
            .database("admin")
            .run_command(doc! {
                "currentOp": 1,
                "ns": format!("{}.{collection}", self.db()),
            })
            .await
            .unwrap();
        reply.get_array("inprog").map_or(0, Vec::len)
    }
}

impl Drop for Mo {
    fn drop(&mut self) {
        // Errore ignorato: il database si cancella con il `DbServer`.
        let script = format!(
            r#"mongo --quiet --port "$YGG_MONGO_PORT" -u root -p "$YGG_DB_PASSWORD" --authenticationDatabase admin --eval "db.getSiblingDB('{}').dropUser('{}')" >/dev/null"#,
            self.db(),
            self.user
        );
        let _ = Command::new("docker")
            .args(["exec", CONTAINER, "sh", "-c", &script])
            .output();
    }
}

// ------------------------------------------------------------- ambiente ----

struct DbSecrets(HashMap<String, (SecretKind, String)>);

impl SecretPort for DbSecrets {
    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>> {
        Box::pin(async move {
            let (kind, value) = self.0.get(id).ok_or(())?;
            Ok(SecretValue {
                kind: *kind,
                username: None,
                value: Zeroizing::new(value.clone()),
            })
        })
    }
}

/// Audit di prova: registra i soggetti e, con un client, il numero di
/// documenti della collezione `clienti` al momento della voce.
#[derive(Default)]
struct RecAudit {
    entries: Mutex<Vec<(String, String, Option<u64>)>>,
    watch: Option<(Client, String)>,
    fail: bool,
}

impl DbAuditSink for RecAudit {
    fn record<'a>(
        &'a self,
        _tenant: &'a str,
        user: &'a str,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<(), ()>> {
        Box::pin(async move {
            if self.fail {
                return Err(());
            }
            let seen = match &self.watch {
                Some((client, db)) => Some(
                    client
                        .database(db)
                        .collection::<Document>("clienti")
                        .count_documents(doc! {})
                        .await
                        .unwrap(),
                ),
                None => None,
            };
            self.entries
                .lock()
                .unwrap()
                .push((user.to_string(), subject.to_string(), seen));
            Ok(())
        })
    }
}

struct OneScript(Script);

impl ScriptSource for OneScript {
    fn find<'a>(&'a self, _id: &'a str) -> BoxFuture<'a, Result<Option<Script>, ()>> {
        Box::pin(async move { Ok(Some(self.0.clone())) })
    }
}

struct NoApprovals;

impl ExecApprovalSource for NoApprovals {
    fn status<'a>(
        &'a self,
        _tenant: &'a str,
        _script_id: &'a str,
        _exec_name: &'a str,
        _code_sha256: &'a str,
        _request_sha256: &'a str,
    ) -> BoxFuture<'a, Result<Option<ApprovalStatus>, ()>> {
        Box::pin(async { Ok(None) })
    }
}

fn policy() -> DestinationPolicy {
    DestinationPolicy {
        allow_loopback: true,
        lookup: Some(Arc::new(|name: &str| {
            [TLS_NAME, MEMBER]
                .contains(&name)
                .then(|| vec![IpAddr::V4(Ipv4Addr::LOCALHOST)])
        })),
        ..DestinationPolicy::default()
    }
}

/// Politica dei test: loopback ammesso in chiaro, i nomi di prova verso
/// `127.0.0.1`.
fn webhooks() -> WebhooksShared {
    let shared = WebhooksShared::default();
    shared.set_policy(policy());
    shared
}

/// Un permesso di database: nome, segreto e host (con la porta del pool
/// nella rete dello script).
struct GrantSpec {
    name: &'static str,
    secret_id: &'static str,
    host: &'static str,
    uri: String,
}

fn script(code: &str, language: Language, port: u16, grants: &[GrantSpec]) -> Script {
    let now = DateTime::now();
    let mut network: Vec<NetworkGrant> = Vec::new();
    for grant in grants {
        let rule = NetworkGrant {
            host: grant.host.to_string(),
            scheme: Scheme::Mongodb,
            port: Some(port),
        };
        if !network.contains(&rule) {
            network.push(rule);
        }
    }
    Script {
        id: ObjectId::new(),
        name: "prova db".to_string(),
        description: String::new(),
        language,
        code: code.to_string(),
        code_sha256: code_sha256(code),
        revision: 1,
        network,
        credentials: Vec::new(),
        exec: Vec::new(),
        databases: grants
            .iter()
            .map(|g| DatabaseGrant {
                name: g.name.to_string(),
                secret_id: g.secret_id.to_string(),
                hosts: vec![g.host.to_string()],
            })
            .collect(),
        unchecked: false,
        created_at: now,
        updated_at: now,
        updated_by: "test".to_string(),
    }
}

struct Run {
    _data: tempfile::TempDir,
    port: ServerScripts,
    shared: ScriptsShared,
    script: Script,
    step: Duration,
}

struct Opts {
    host: &'static str,
    options: &'static str,
    language: Language,
    audit: Arc<dyn DbAuditSink>,
    uri: Option<String>,
    step: Duration,
    extra: Vec<GrantSpec>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            host: MEMBER,
            options: "replicaSet=rs0",
            language: Language::Javascript,
            audit: Arc::new(NoDbAudit),
            uri: None,
            step: STEP,
            extra: Vec::new(),
        }
    }
}

async fn prepare(mo: &Mo, code: &str, opts: Opts) -> Run {
    let mut grants = vec![GrantSpec {
        name: GRANT,
        secret_id: SECRET_ID,
        host: opts.host,
        uri: opts.uri.unwrap_or_else(|| mo.uri(opts.host, opts.options)),
    }];
    grants.extend(opts.extra);
    prepare_with(
        code,
        opts.language,
        mo.port(),
        grants,
        opts.audit,
        opts.step,
    )
    .await
}

async fn prepare_with(
    code: &str,
    language: Language,
    port: u16,
    grants: Vec<GrantSpec>,
    audit: Arc<dyn DbAuditSink>,
    step: Duration,
) -> Run {
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    own_mongo::set(&shared, vec![("10.200.0.1".parse().unwrap(), 27017)]);
    let s = script(code, language, port, &grants);
    let secrets = grants
        .iter()
        .map(|g| {
            (
                g.secret_id.to_string(),
                (SecretKind::Database, g.uri.clone()),
            )
        })
        .collect();
    let port = ServerScripts {
        tenant: "acme".to_string(),
        scripts: shared.clone(),
        source: Arc::new(OneScript(s.clone())),
        secrets: Arc::new(DbSecrets(secrets)),
        webhooks: webhooks(),
        approvals: Arc::new(NoApprovals),
        timezone: "Europe/Rome".to_string(),
        audit,
    };
    Run {
        _data: data,
        port,
        shared,
        script: s,
        step,
    }
}

fn request(script: &Script) -> ScriptRun {
    ScriptRun {
        script_id: script.id.to_hex(),
        vars: [("caller.number".to_string(), "3990001122".to_string())].into(),
        outputs: vec!["r".to_string()],
        destinations: Vec::new(),
        origin: ScriptOrigin::Actuator {
            name: "benvenuto".to_string(),
            run_id: "6760a1b2c3d4e5f607182930".to_string(),
        },
    }
}

impl Run {
    #[allow(clippy::result_large_err)]
    async fn go(&self) -> Result<ScriptOutcome, ScriptFailure> {
        self.port.run(request(&self.script), self.step).await
    }

    async fn results(&self) -> (Value, ScriptOutcome) {
        let outcome = match self.go().await {
            Ok(outcome) => outcome,
            Err(failure) => panic!("corsa fallita: {failure:?} {:?}", failure.record.error),
        };
        let r = outcome.vars.get("r").cloned().unwrap_or_default();
        (serde_json::from_str(&r).unwrap(), outcome)
    }
}

/// Codice JavaScript che esegue `ops` e restituisce in `r` l'esito di ognuna:
/// `{ok}` oppure `{err, message, sqlstate}`.
fn js(ops: &str, keep: &str) -> String {
    format!(
        r#"const OPS = [{ops}];
const KEEP = {keep};
function main(vars) {{
  const out = [];
  for (const op of OPS) {{
    try {{ out.push({{ ok: KEEP(op()) }}); }}
    catch (e) {{
      if (e.code === undefined) throw e;
      out.push({{ err: e.code, message: e.message, sqlstate: e.sqlstate }});
    }}
  }}
  return {{ vars: {{ r: JSON.stringify(out) }} }};
}}"#
    )
}

const ALL: &str = "(x) => x";

fn codes(results: &Value) -> Vec<String> {
    results
        .as_array()
        .unwrap()
        .iter()
        .map(|r| match &r["err"] {
            Value::String(code) => code.clone(),
            _ => "ok".to_string(),
        })
        .collect()
}

// ---------------------------------------------------- lettura e scrittura ----

#[tokio::test]
async fn mongo_find_count_insert_update_delete() {
    let mo = Mo::new().await;
    let code = r#"function main(vars) {
  const ins = db.insert("crm", "clienti", [
    { nome: "Rossi", telefono: vars["caller.number"], quando: { $date: "2026-12-19T10:00:00Z" },
      grande: { $numberLong: "9007199254740993" }, n: 1 },
    { nome: "Bianchi", telefono: "3990009999", n: 2 },
  ]);
  const one = db.insert("crm", "clienti", { nome: "Verdi", n: 3 });
  const f = db.find("crm", "clienti", { telefono: vars["caller.number"] },
    { projection: { nome: 1, quando: 1, grande: 1 }, limit: 1 });
  const id = f.docs[0]._id;
  const back = db.find("crm", "clienti", { _id: id }, { projection: { _id: 0, nome: 1 } });
  const u = db.update("crm", "clienti", { _id: id }, { $set: { scaduto: true }, $inc: { n: 10 } });
  const up = db.update("crm", "clienti", { nome: "Neri" }, { $set: { n: 4 } }, { upsert: true });
  const many = db.update("crm", "clienti", { n: { $lt: 5 } }, { $set: { basso: true } }, { many: true });
  const sorted = db.find("crm", "clienti", {}, { sort: { n: -1 }, projection: { _id: 0, n: 1 } });
  const c = db.count("crm", "clienti", { basso: true });
  const d = db.delete("crm", "clienti", { basso: true });
  const dm = db.delete("crm", "clienti", { basso: true }, { many: true });
  const left = db.count("crm", "clienti", {});
  return { vars: { r: JSON.stringify({ ins, one, f, back, u, up, many, sorted, c, d, dm, left,
    frozen: Object.isFrozen(f.docs[0]) }) } };
}"#;
    let audit = Arc::new(RecAudit::default());
    let run = prepare(
        &mo,
        code,
        Opts {
            audit: audit.clone(),
            ..Opts::default()
        },
    )
    .await;
    let (r, outcome) = run.results().await;
    assert_eq!(r["ins"]["inserted_ids"].as_array().unwrap().len(), 2);
    assert!(r["ins"]["inserted_ids"][0]["$oid"].is_string(), "{r}");
    assert!(r["one"]["inserted_ids"][0]["$oid"].is_string(), "{r}");
    // Extended JSON rilassato in uscita.
    let doc = &r["f"]["docs"][0];
    assert_eq!(doc["nome"], json!("Rossi"));
    assert_eq!(doc["quando"], json!({ "$date": "2026-12-19T10:00:00Z" }));
    assert_eq!(doc["grande"], json!({ "$numberLong": "9007199254740993" }));
    assert_eq!(doc["_id"], r["ins"]["inserted_ids"][0]);
    assert_eq!(r["f"]["truncated"], json!(false));
    // `{"$oid"}` rimandato nel filtro.
    assert_eq!(
        r["back"],
        json!({ "docs": [{ "nome": "Rossi" }], "truncated": false })
    );
    assert_eq!(
        r["u"],
        json!({ "matched": 1, "modified": 1, "upserted_id": null })
    );
    assert_eq!(r["up"]["matched"], json!(0));
    assert!(r["up"]["upserted_id"]["$oid"].is_string(), "{r}");
    assert_eq!(r["many"]["matched"], json!(3));
    assert_eq!(
        r["sorted"]["docs"],
        json!([{ "n": 11 }, { "n": 4 }, { "n": 3 }, { "n": 2 }])
    );
    assert_eq!(r["c"], json!({ "count": 3 }));
    assert_eq!(r["d"], json!({ "deleted": 1 }));
    assert_eq!(r["dm"], json!({ "deleted": 2 }));
    assert_eq!(r["left"], json!({ "count": 1 }));
    assert_eq!(r["frozen"], json!(true));
    assert_eq!(mo.count("clienti", doc! {}).await, 1);
    // Audit: una voce per scrittura (2 insert, 3 update, 2 delete).
    let entries = audit.entries.lock().unwrap().clone();
    assert_eq!(entries.len(), 7, "{entries:?}");
    for (user, subject, _) in &entries {
        assert_eq!(user, &format!("script:{}", run.script.id.to_hex()));
        assert!(
            subject.starts_with(&format!(
                "prova db db crm mongodb {MEMBER}:{}/{} ",
                mo.port(),
                mo.db()
            )),
            "{subject}"
        );
        assert!(subject.contains(" clienti sha "), "{subject}");
        assert!(subject.ends_with(" da actuator benvenuto run 6760a1b2c3d4e5f607182930"));
        assert!(!subject.contains(&mo.password) && !subject.contains(&mo.user));
    }
    assert!(
        entries[0].1.contains(" insert clienti "),
        "{}",
        entries[0].1
    );
    assert!(
        entries[2].1.contains(" update clienti "),
        "{}",
        entries[2].1
    );
    assert!(
        entries[5].1.contains(" delete clienti "),
        "{}",
        entries[5].1
    );
    // Registro: motore, operazione, collezione, impronta, esiti.
    let db = &outcome.record.db;
    assert_eq!(db.len(), 12);
    assert!(
        db.iter()
            .all(|e| e.engine == "mongodb" && e.error.is_none())
    );
    assert_eq!(db[0].op, "insert");
    assert_eq!(db[0].verb, "clienti");
    assert_eq!(db[0].sha.len(), 12);
    assert_eq!(db[0].affected, Some(2));
    assert_eq!(db[2].rows, Some(1));
    assert_eq!(db[8].count, Some(3));
    // §22: il filtro in Extended JSON come testo; nessuno per `insert`.
    assert_eq!(db[0].sql, None);
    assert_eq!(db[1].sql, None);
    assert_eq!(db[2].sql.as_deref(), Some(r#"{"telefono":"3990001122"}"#));
    assert!(
        db[4]
            .sql
            .as_deref()
            .is_some_and(|t| t.starts_with(r#"{"_id":{"$oid":""#)),
        "{:?}",
        db[4].sql
    );
    assert_eq!(db[8].sql.as_deref(), Some(r#"{"basso":true}"#));
    assert_eq!(db[11].sql.as_deref(), Some("{}"));
}

#[tokio::test]
async fn mongo_python_find_and_write() {
    let mo = Mo::new().await;
    let code = r#"import json

def main(vars):
    ins = db.insert("crm", "clienti", [{"nome": "Rossi", "n": 1}, {"nome": "Bianchi", "n": 2}])
    f = db.find("crm", "clienti", {"nome": "Rossi"}, projection={"nome": 1})
    oid = f.docs[0]["_id"]
    u = db.update("crm", "clienti", {"_id": oid}, {"$set": {"n": 5}})
    c = db.count("crm", "clienti", {"n": {"$gte": 2}})
    d = db.delete("crm", "clienti", {}, many=True)
    try:
        db.find("crm", "clienti", {"$where": "true"})
        bad = "no"
    except DbError as e:
        bad = e.code
    return {"vars": {"r": json.dumps({"ids": len(ins.inserted_ids), "nome": f.docs[0]["nome"],
                                      "oid": "$oid" in oid, "matched": u.matched,
                                      "count": c.count, "deleted": d.deleted, "bad": bad})}}
"#;
    let run = prepare(
        &mo,
        code,
        Opts {
            language: Language::Python,
            ..Opts::default()
        },
    )
    .await;
    let (r, _) = run.results().await;
    assert_eq!(
        r,
        json!({ "ids": 2, "nome": "Rossi", "oid": true, "matched": 1, "count": 2,
                "deleted": 2, "bad": "invalid_request" })
    );
    assert_eq!(mo.count("clienti", doc! {}).await, 0);
}

#[tokio::test]
async fn mongo_find_truncated() {
    let mo = Mo::new().await;
    let docs: Vec<Document> = (0..150).map(|i| doc! { "i": i }).collect();
    mo.coll("molti").insert_many(docs).await.unwrap();
    let ops = r#"
      () => db.find("crm", "molti", {}),
      () => db.find("crm", "molti", {}, { limit: 5, sort: { i: 1 } }),
      () => db.find("crm", "molti", {}, { limit: 1000 }),
      () => db.find("crm", "molti", {}, { limit: 1001 }),
      () => db.find("crm", "molti", {}, { skip: 148, sort: { i: 1 } }),
    "#;
    let keep = "(x) => ({ n: x.docs.length, t: x.truncated, first: x.docs[0] && x.docs[0].i })";
    let run = prepare(&mo, &js(ops, keep), Opts::default()).await;
    let (r, outcome) = run.results().await;
    assert_eq!(r[0]["ok"]["n"], json!(100));
    assert_eq!(r[0]["ok"]["t"], json!(true));
    assert_eq!(r[1]["ok"], json!({ "n": 5, "t": true, "first": 0 }));
    assert_eq!(r[2]["ok"]["n"], json!(150));
    assert_eq!(r[2]["ok"]["t"], json!(false));
    assert_eq!(codes(&r)[3], "invalid_request");
    assert_eq!(r[4]["ok"], json!({ "n": 2, "t": false, "first": 148 }));
    assert!(outcome.record.db[0].truncated);
    assert_eq!(outcome.record.db[0].rows, Some(100));
}

#[tokio::test]
async fn mongo_writes_audited_before_execution() {
    let mo = Mo::new().await;
    let ops = r#"
      () => db.insert("crm", "clienti", { nome: "Rossi" }),
      () => db.insert("crm", "clienti", [{ nome: "Bianchi" }, { nome: "Verdi" }]),
      () => db.delete("crm", "clienti", {}, { many: true }),
    "#;
    let audit = Arc::new(RecAudit {
        watch: Some((mo.admin.clone(), mo.db().to_string())),
        ..RecAudit::default()
    });
    let run = prepare(
        &mo,
        &js(ops, ALL),
        Opts {
            audit: audit.clone(),
            ..Opts::default()
        },
    )
    .await;
    let (r, _) = run.results().await;
    assert_eq!(codes(&r), ["ok", "ok", "ok"]);
    // Ogni voce è scritta prima della sua scrittura: i documenti contati al
    // momento della voce sono quelli di prima.
    let seen: Vec<Option<u64>> = audit
        .entries
        .lock()
        .unwrap()
        .iter()
        .map(|(_, _, seen)| *seen)
        .collect();
    assert_eq!(seen, [Some(0), Some(1), Some(3)]);

    // Audit che fallisce: nessuna scrittura, `audit`; le letture passano.
    let failing = Arc::new(RecAudit {
        fail: true,
        ..RecAudit::default()
    });
    let ops = r#"
      () => db.insert("crm", "clienti", { nome: "Rossi" }),
      () => db.update("crm", "clienti", {}, { $set: { a: 1 } }, { upsert: true }),
      () => db.delete("crm", "clienti", {}),
      () => db.count("crm", "clienti", {}),
    "#;
    let run = prepare(
        &mo,
        &js(ops, ALL),
        Opts {
            audit: failing,
            ..Opts::default()
        },
    )
    .await;
    let (r, outcome) = run.results().await;
    assert_eq!(codes(&r), ["audit", "audit", "audit", "ok"]);
    assert_eq!(r[3]["ok"], json!({ "count": 0 }));
    assert_eq!(mo.count("clienti", doc! {}).await, 0);
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("audit"));
}

// ------------------------------------------------------------------ ponte ----

/// Saluto SOCKS5 a mano: metodi offerti, poi (se c'è) utente e password.
/// Restituisce le risposte del ponte (metodo scelto, esito
/// dell'autenticazione).
async fn socks_hello(
    stream: &mut TcpStream,
    methods: &[u8],
    credentials: Option<(&str, &str)>,
) -> (u8, Option<u8>) {
    let mut hello = vec![5, u8::try_from(methods.len()).unwrap()];
    hello.extend_from_slice(methods);
    stream.write_all(&hello).await.unwrap();
    let mut choice = [0u8; 2];
    stream.read_exact(&mut choice).await.unwrap();
    let Some((user, password)) = credentials else {
        return (choice[1], None);
    };
    if choice[1] != 2 {
        return (choice[1], None);
    }
    let mut auth = vec![1, u8::try_from(user.len()).unwrap()];
    auth.extend_from_slice(user.as_bytes());
    auth.push(u8::try_from(password.len()).unwrap());
    auth.extend_from_slice(password.as_bytes());
    stream.write_all(&auth).await.unwrap();
    let mut status = [0u8; 2];
    stream.read_exact(&mut status).await.unwrap();
    (choice[1], Some(status[1]))
}

/// `CONNECT` verso un nome: il codice di risposta del ponte.
async fn socks_connect(stream: &mut TcpStream, host: &str, port: u16) -> u8 {
    let mut request = vec![5, 1, 0, 3, u8::try_from(host.len()).unwrap()];
    request.extend_from_slice(host.as_bytes());
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request).await.unwrap();
    let mut reply = [0u8; 10];
    stream.read_exact(&mut reply).await.unwrap();
    reply[1]
}

#[tokio::test]
async fn mongo_bridge_checks_every_connect() {
    let mo = Mo::new().await;
    // Corsa vera, due permessi: «seme» elenca solo `127.0.0.1`, e il
    // replica set annuncia il suo membro come `localhost` (non elencato):
    // in connessione diretta il membro annunciato non si contatta mai e la
    // lettura va all'host della stringa; «crm» elenca `localhost` e legge.
    mo.coll("clienti")
        .insert_one(doc! { "nome": "Rossi" })
        .await
        .unwrap();
    let ops = r#"
      () => db.find("seme", "clienti", {}),
      () => db.find("crm", "clienti", {}, { projection: { _id: 0 } }),
    "#;
    let run = prepare(
        &mo,
        &js(ops, ALL),
        Opts {
            extra: vec![GrantSpec {
                name: "seme",
                secret_id: SECRET_ID_2,
                host: "127.0.0.1",
                uri: mo.uri("127.0.0.1", "replicaSet=rs0"),
            }],
            ..Opts::default()
        },
    )
    .await;
    let (r, outcome) = run.results().await;
    assert_eq!(codes(&r), ["ok", "ok"], "{r}");
    assert_eq!(
        r[1]["ok"],
        json!({ "docs": [{ "nome": "Rossi" }], "truncated": false })
    );
    assert_eq!(outcome.record.db[0].engine, "mongodb");
    assert!(outcome.record.db.iter().all(|e| e.error.is_none()));

    // Il ponte a mano, sullo stesso stato condiviso.
    let slot: BridgeSlot = run.shared.db_bridge.clone();
    let bridge = Bridge::get_or_start(&slot).await.unwrap();
    assert!(bridge.addr().ip().is_loopback());
    let ctx = ConnectCtx::fixture(
        "acme",
        Vec::new(),
        Vec::new(),
        vec![("10.200.0.1".parse().unwrap(), 27017)],
        true,
        HostAddrs::fixture(Some(Vec::new()), Some(Vec::new())),
        policy(),
    );
    let ticket = bridge.register(BridgeRun {
        hosts: vec![(MEMBER.to_string(), mo.port())],
        tls: TlsWant::Disable,
        ctx,
        budget: WireBudget::new(4 << 20),
    });
    let user = ticket.username.to_string();
    let password = ticket.password.to_string();

    // Senza credenziali: nessun metodo accettabile.
    let mut s = TcpStream::connect(bridge.addr()).await.unwrap();
    assert_eq!(socks_hello(&mut s, &[0], None).await, (0xff, None));
    // Password sbagliata: rifiutata.
    let mut s = TcpStream::connect(bridge.addr()).await.unwrap();
    assert_eq!(
        socks_hello(&mut s, &[0, 2], Some((&user, "x"))).await,
        (2, Some(1))
    );
    // Credenziali della corsa, host coperto: tunnel aperto, il server
    // risponde a un `hello` (OP_MSG).
    let mut s = TcpStream::connect(bridge.addr()).await.unwrap();
    assert_eq!(
        socks_hello(&mut s, &[2], Some((&user, &password))).await,
        (2, Some(0))
    );
    assert_eq!(socks_connect(&mut s, MEMBER, mo.port()).await, 0);
    let body = mongodb::bson::to_vec(&doc! { "hello": 1, "$db": "admin" }).unwrap();
    let mut message = Vec::new();
    let length = 16 + 4 + 1 + body.len();
    message.extend_from_slice(&i32::try_from(length).unwrap().to_le_bytes());
    message.extend_from_slice(&1i32.to_le_bytes());
    message.extend_from_slice(&0i32.to_le_bytes());
    message.extend_from_slice(&2013i32.to_le_bytes());
    message.extend_from_slice(&0u32.to_le_bytes());
    message.push(0);
    message.extend_from_slice(&body);
    s.write_all(&message).await.unwrap();
    let mut header = [0u8; 16];
    s.read_exact(&mut header).await.unwrap();
    assert_eq!(i32::from_le_bytes(header[12..16].try_into().unwrap()), 2013);
    assert_eq!(ticket.tunnels(), 1);
    assert_eq!(ticket.refusal(), None);
    // Host non coperto (stesso indirizzo, altro nome): rifiutato.
    let mut other = TcpStream::connect(bridge.addr()).await.unwrap();
    socks_hello(&mut other, &[2], Some((&user, &password))).await;
    assert_eq!(socks_connect(&mut other, "127.0.0.1", mo.port()).await, 2);
    assert_eq!(ticket.refusal(), Some(DbCode::NotGranted));
    // Porta diversa: rifiutata.
    let mut other = TcpStream::connect(bridge.addr()).await.unwrap();
    socks_hello(&mut other, &[2], Some((&user, &password))).await;
    assert_eq!(socks_connect(&mut other, MEMBER, 1).await, 2);

    // Corsa finita: tunnel chiuso, credenziali rifiutate.
    drop(ticket);
    let mut rest = Vec::new();
    let closed = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut rest)).await;
    assert!(
        closed.is_ok(),
        "tunnel ancora aperto dopo la fine della corsa"
    );
    let mut s = TcpStream::connect(bridge.addr()).await.unwrap();
    assert_eq!(
        socks_hello(&mut s, &[2], Some((&user, &password))).await,
        (2, Some(1))
    );
}

#[tokio::test]
async fn mongo_own_mongo_blocked() {
    let logs = capture_logs();
    let mo = Mo::new().await;
    let ops = r#"
      () => db.find("crm", "clienti", {}),
      () => db.insert("crm", "clienti", { a: 1 }),
    "#;
    let audit = Arc::new(RecAudit::default());
    let run = prepare(
        &mo,
        &js(ops, ALL),
        Opts {
            host: "127.0.0.1",
            audit: audit.clone(),
            ..Opts::default()
        },
    )
    .await;
    // Il pool del test fa da MongoDB del centralino, e la piattaforma
    // ammette lo stesso indirizzo e porta: vince il blocco.
    own_mongo::set(&run.shared, vec![("127.0.0.1".parse().unwrap(), mo.port())]);
    *run.shared.db_networks.write().unwrap() = Arc::new(vec![ScriptDbNetwork {
        network: Cidr::parse("127.0.0.0/8").unwrap(),
        ports: vec![mo.port()],
        tenants: None,
    }]);
    let (r, outcome) = run.results().await;
    assert_eq!(codes(&r), ["blocked", "blocked"]);
    assert!(audit.entries.lock().unwrap().is_empty());
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("blocked"));
    assert_eq!(mo.count("clienti", doc! {}).await, 0);
    let log = logs.text();
    let id = run.script.id.to_hex();
    assert!(
        log.lines().any(|line| line.contains("WARN")
            && line.contains("MongoDB del centralino rifiutata")
            && line.contains("tenant=acme")
            && line.contains(&format!("script={id}"))),
        "warn con tenant e script assente"
    );
}

// ------------------------------------------------------------------ tempo ----

/// Un filtro che non trova nulla e costa ~30 ms per documento.
const SLOW: &str = r#"{ $expr: { $lt: [ { $reduce: { input: { $range: [0, { $add: [1000000, "$i"] }] },
  initialValue: 0, in: { $add: ["$$value", 1] } } }, 0 ] } }"#;

#[tokio::test]
async fn mongo_timeout_uses_max_time_ms() {
    let mo = Mo::new().await;
    let docs: Vec<Document> = (0..400).map(|i| doc! { "i": i }).collect();
    mo.coll("lenti").insert_many(docs).await.unwrap();
    // Tempo dell'operazione: `timeout`, e il server smette da sé
    // (`maxTimeMS`) anche per la scrittura.
    let ops = format!(
        r#"
      () => db.find("crm", "lenti", {SLOW}, {{ timeout_ms: 600 }}),
      () => db.update("crm", "lenti", {SLOW}, {{ $set: {{ x: 1 }} }}, {{ many: true, timeout_ms: 600 }}),
      () => db.count("crm", "lenti", {{}}),
    "#
    );
    let run = prepare(&mo, &js(&ops, ALL), Opts::default()).await;
    let started = Instant::now();
    let (r, outcome) = run.results().await;
    assert_eq!(codes(&r), ["timeout", "timeout", "ok"], "{r}");
    assert_eq!(r[2]["ok"], json!({ "count": 400 }));
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("timeout"));
    assert!(
        wait_for_ops(&mo, "lenti").await,
        "operazioni ancora in corso sul server"
    );

    // Passo che scade a metà operazione (timeout_ms più lungo del passo):
    // il client si chiude e il server smette entro il tempo del passo.
    let ops = format!(
        r#"
      () => db.find("crm", "lenti", {SLOW}, {{ timeout_ms: 30000 }}),
    "#
    );
    let run = prepare(
        &mo,
        &js(&ops, ALL),
        Opts {
            step: Duration::from_secs(2),
            ..Opts::default()
        },
    )
    .await;
    let started = Instant::now();
    let failure = run.go().await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(failure.record.db.len(), 1);
    assert_eq!(failure.record.db[0].error.as_deref(), Some("timeout"));
    assert!(
        wait_for_ops(&mo, "lenti").await,
        "operazione ancora in corso sul server dopo la fine del passo"
    );
    assert_eq!(mo.count("lenti", doc! { "x": 1 }).await, 0);
}

/// Nessuna operazione in corso sulla collezione entro 1,5 s.
async fn wait_for_ops(mo: &Mo, collection: &str) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(1500) {
        if mo.running(collection).await == 0 {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

// -------------------------------------------------------------- segreti ----

#[tokio::test]
async fn mongo_echo_password_is_masked() {
    // §20.3: password mascherata ovunque nei testi; nei dati solo un valore
    // uguale per intero; mai sottostringhe.
    let logs = capture_logs();
    let password = "Pw@:/%x-eco-7b21";
    let mo = Mo::with_password(password).await;
    mo.coll("eco")
        .insert_many([
            doc! { "i": 0, "t": password },
            doc! { "i": 1, "t": encode(password) },
            doc! { "i": 2, "t": format!("prima {password} dopo") },
            doc! { "i": 3, "t": &mo.user },
        ])
        .await
        .unwrap();
    let ops = format!(
        r#"
      () => db.find("crm", "eco", {{}}, {{ sort: {{ i: 1 }} }}),
      () => {{
        const t = db.find("crm", "eco", {{ i: 2 }}).docs[0].t;
        log.info("riga " + t);
        db.insert("crm", "eco", {{ _id: t }});
        return db.insert("crm", "eco", {{ _id: t }});
      }},
      () => db.insert("crm", "eco", {{ _id: {password:?} }}),
      () => db.insert("crm", "eco", {{ _id: {password:?} }}),
      () => db.count("crm", "eco", {{ t: {password:?} }}),
    "#
    );
    let keep = "(x) => x.docs ? x.docs.map((d) => d.t.length) : x";
    let run = prepare(&mo, &js(&ops, keep), Opts::default()).await;
    let (r, outcome) = run.results().await;
    // Uguale alla password (com'è e codificata) → `***`; la riga che la
    // contiene resta intera (6 + 16 + 5); l'utente nei dati com'è.
    assert_eq!(r[0]["ok"], json!([3, 3, 27, mo.user.len()]));
    // Chiave doppia: il messaggio del server ripete il valore, mascherato.
    assert_eq!(codes(&r)[1..], ["database", "ok", "database", "ok"]);
    assert_eq!(r[4]["ok"], json!({ "count": 1 }));
    // Il filtro nel registro, con la password mascherata.
    assert_eq!(
        outcome.record.db.last().and_then(|e| e.sql.as_deref()),
        Some(r#"{"t":"***"}"#)
    );
    let m1 = r[1]["message"].as_str().unwrap();
    assert!(
        m1.contains("prima *** dopo") && m1.contains("E11000"),
        "{m1}"
    );
    assert_eq!(r[1]["sqlstate"], json!("11000"));
    let m3 = r[3]["message"].as_str().unwrap();
    assert!(m3.contains("***") && !m3.contains(password), "{m3}");
    // Registro e log del server: né password né utente.
    let text = serde_json::to_string(&outcome.record).unwrap();
    assert!(text.contains("riga prima *** dopo"), "{text}");
    let log = logs.text();
    for secret in [password, encode(password).as_str(), mo.user.as_str()] {
        assert!(!text.contains(secret), "{secret} nel registro: {text}");
        assert!(!log.contains(secret), "{secret} nel log");
    }
}

#[tokio::test]
async fn mongo_auth_failure_is_auth() {
    let logs = capture_logs();
    let mo = Mo::new().await;
    let wrong = format!(
        "mongodb://{}:{}@{MEMBER}:{}/{}?authSource={}&replicaSet=rs0",
        mo.user,
        "Password-Sbagliata-55",
        mo.port(),
        mo.db(),
        mo.db()
    );
    let ops = r#"
      () => db.find("crm", "clienti", {}),
      () => db.insert("crm", "clienti", { a: 1 }),
    "#;
    let run = prepare(
        &mo,
        &js(ops, ALL),
        Opts {
            uri: Some(wrong),
            ..Opts::default()
        },
    )
    .await;
    let (r, outcome) = run.results().await;
    assert_eq!(codes(&r), ["auth", "auth"], "{r}");
    // Nessun testo del driver né del server per `auth`.
    assert_eq!(
        r[0]["message"],
        json!("operazione sul database non riuscita: auth")
    );
    assert!(outcome.record.db.iter().all(|e| e.message.is_none()));
    let log = logs.text();
    for secret in ["Password-Sbagliata-55", mo.user.as_str()] {
        assert!(!log.contains(secret), "{secret} nel log");
    }
    assert_eq!(mo.count("clienti", doc! {}).await, 0);
}

#[tokio::test]
async fn mongo_connections_closed_after_run() {
    // Nessuna connessione dell'utente resta aperta dopo la corsa (client
    // chiuso e tunnel del ponte revocati).
    let mo = Mo::new().await;
    let run = prepare(
        &mo,
        &js(r#"() => db.count("crm", "clienti", {})"#, ALL),
        Opts::default(),
    )
    .await;
    let (r, _) = run.results().await;
    assert_eq!(codes(&r), ["ok"]);
    let user = mo.user.clone();
    let admin = mo.admin.clone();
    let mut open = usize::MAX;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let reply = admin
            .database("admin")
            .run_command(doc! {
                "currentOp": 1,
                "$all": true,
                "effectiveUsers.user": &user,
            })
            .await
            .unwrap();
        open = reply.get_array("inprog").map_or(0, Vec::len);
        if open == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(open, 0, "connessioni dell'utente ancora aperte");
}

// ------------------------------------------------------- server ostile ----

/// Un messaggio `OP_MSG` letto: il documento della sezione 0, o `None` a
/// connessione chiusa.
async fn read_op_msg<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> Option<(i32, Document)> {
    let mut header = [0u8; 16];
    stream.read_exact(&mut header).await.ok()?;
    let length = usize::try_from(i32::from_le_bytes(header[0..4].try_into().ok()?)).ok()?;
    let request_id = i32::from_le_bytes(header[4..8].try_into().ok()?);
    let mut rest = vec![0u8; length.checked_sub(16)?];
    stream.read_exact(&mut rest).await.ok()?;
    // flagBits, poi la sezione di tipo 0.
    if rest.get(4) != Some(&0) {
        return None;
    }
    let document = Document::from_reader(&rest[5..]).ok()?;
    Some((request_id, document))
}

async fn write_op_msg<S: tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    response_to: i32,
    document: &Document,
) -> bool {
    let body = mongodb::bson::to_vec(document).unwrap();
    let mut message = Vec::new();
    let length = 16 + 4 + 1 + body.len();
    message.extend_from_slice(&i32::try_from(length).unwrap().to_le_bytes());
    message.extend_from_slice(&7i32.to_le_bytes());
    message.extend_from_slice(&response_to.to_le_bytes());
    message.extend_from_slice(&2013i32.to_le_bytes());
    message.extend_from_slice(&0u32.to_le_bytes());
    message.push(0);
    message.extend_from_slice(&body);
    stream.write_all(&message).await.is_ok()
}

/// Un finto `mongod` del replica set `rs0`: risponde a `hello` con
/// `hello_reply` e a ogni altro comando con un cursore vuoto; con
/// `oversize`, a `find` un header che annuncia quella lunghezza.
async fn fake_mongod<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    mut stream: S,
    hello_reply: Document,
    oversize: Option<i32>,
) {
    while let Some((request_id, command)) = read_op_msg(&mut stream).await {
        let name = command.keys().next().cloned().unwrap_or_default();
        if let Some(length) = oversize
            && name == "find"
        {
            let mut header = Vec::new();
            header.extend_from_slice(&length.to_le_bytes());
            header.extend_from_slice(&7i32.to_le_bytes());
            header.extend_from_slice(&request_id.to_le_bytes());
            header.extend_from_slice(&2013i32.to_le_bytes());
            let _ = stream.write_all(&header).await;
            // Il corpo non arriva mai: senza il controllo del ponte il
            // driver aspetterebbe fino alla fine del passo.
            std::future::pending::<()>().await;
        }
        let reply = if ["hello", "isMaster", "ismaster"].contains(&name.as_str()) {
            hello_reply.clone()
        } else {
            doc! { "ok": 1, "cursor": { "id": 0i64, "ns": "x.y", "firstBatch": [] } }
        };
        if !write_op_msg(&mut stream, request_id, &reply).await {
            return;
        }
    }
}

fn hello_doc(primary: bool, me: &str, hosts: &[&str], primary_name: &str) -> Document {
    let mut reply = doc! {
        "ok": 1,
        "isWritablePrimary": primary,
        "secondary": !primary,
        "setName": "rs0",
        "setVersion": 1,
        "hosts": hosts,
        "primary": primary_name,
        "me": me,
        "maxBsonObjectSize": 16_777_216,
        "maxMessageSizeBytes": 48_000_000,
        "maxWriteBatchSize": 100_000,
        "localTime": DateTime::now(),
        "logicalSessionTimeoutMinutes": 30,
        "connectionId": 1,
        "minWireVersion": 0,
        "maxWireVersion": 13,
    };
    if primary {
        reply.insert(
            "electionId",
            ObjectId::parse_str("7fffffff0000000000000009").unwrap(),
        );
    }
    reply
}

/// Un socket Unix in ascolto che conta le connessioni (mai servite).
fn unix_trap(path: &std::path::Path) -> Arc<AtomicUsize> {
    let unix = tokio::net::UnixListener::bind(path).unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = accepted.clone();
    tokio::spawn(async move {
        while let Ok((_stream, _)) = unix.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    accepted
}

/// I membri annunciati da un server ostile: il socket Unix e mille host.
fn announced(me: &str, socket: &str) -> Vec<String> {
    let mut hosts = vec![me.to_string(), socket.to_string()];
    hosts.extend((0..1000).map(|i| format!("h{i}.example.test:27017")));
    hosts
}

/// Una corsa contro il finto `mongod` sulla porta `port`: permessi
/// `(nome, segreto, opzioni della stringa)` tutti verso `localhost:port`.
async fn hostile_run(ops: &str, port: u16, grants: &[(&'static str, &'static str, &str)]) -> Run {
    let grants = grants
        .iter()
        .map(|(name, secret_id, options)| GrantSpec {
            name,
            secret_id,
            host: MEMBER,
            uri: format!("mongodb://{MEMBER}:{port}/crm?replicaSet=rs0{options}"),
        })
        .collect();
    prepare_with(
        &js(ops, ALL),
        Language::Javascript,
        port,
        grants,
        Arc::new(NoDbAudit),
        STEP,
    )
    .await
}

#[tokio::test]
async fn mongo_announced_members_never_contacted() {
    // Il server elencato si dichiara primario e annuncia un membro
    // `….sock` (che il driver aprirebbe come socket Unix, fuori dal ponte)
    // e mille host. In connessione diretta nessuno dei due si contatta:
    // le operazioni vanno all'host della stringa, il socket non riceve mai
    // un `connect` e il ponte vede solo le connessioni del client.
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("m.sock");
    let socket_name = socket.to_str().unwrap().to_string();
    let trap = unix_trap(&socket);
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let me = format!("{MEMBER}:{port}");
    let hosts = announced(&me, &socket_name);
    let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
    let (port, accepted) = fake_tcp_at(port, hello_doc(true, &me, &hosts, &me), None).await;
    let ops = r#"
      () => db.find("crm", "clienti", {}),
      () => db.insert("crm", "clienti", { a: 1 }),
      () => db.count("crm", "clienti", {}),
    "#;
    let run = hostile_run(ops, port, &[(GRANT, SECRET_ID, "")]).await;
    let (r, _) = tokio::time::timeout(Duration::from_secs(30), run.results())
        .await
        .expect("corsa ferma");
    assert_eq!(codes(&r), ["ok", "ok", "ok"], "{r}");
    // Il tempo di un giro dei monitor e della chiusura.
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(
        trap.load(Ordering::SeqCst),
        0,
        "il socket Unix annunciato ha ricevuto un connect"
    );
    let bridge = Bridge::get_or_start(&run.shared.db_bridge).await.unwrap();
    let connects = bridge.connects();
    // Monitor e pool dell'unico host elencato (più al massimo una
    // riapertura): nessun tentativo verso i mille host annunciati.
    assert!((1..=4).contains(&connects), "CONNECT al ponte: {connects}");
    assert_eq!(accepted.load(Ordering::SeqCst), connects);
}

#[tokio::test]
async fn mongo_no_primary_among_listed_hosts() {
    // L'host elencato è un secondario e dice che il primario è un socket
    // Unix: scritture e letture predefinite → `network` con il motivo; una
    // `readPreference` che ammette i secondari legge dall'host elencato.
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("p.sock");
    let socket_name = socket.to_str().unwrap().to_string();
    let trap = unix_trap(&socket);
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let me = format!("{MEMBER}:{port}");
    let hosts = announced(&me, &socket_name);
    let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
    let (port, _) = fake_tcp_at(port, hello_doc(false, &me, &hosts, &socket_name), None).await;
    let ops = r#"
      () => db.find("crm", "clienti", {}),
      () => db.insert("crm", "clienti", { a: 1 }),
      () => db.find("sec", "clienti", {}),
    "#;
    let run = hostile_run(
        ops,
        port,
        &[
            (GRANT, SECRET_ID, ""),
            ("sec", SECRET_ID_2, "&readPreference=secondaryPreferred"),
        ],
    )
    .await;
    let (r, _) = tokio::time::timeout(Duration::from_secs(30), run.results())
        .await
        .expect("corsa ferma");
    assert_eq!(codes(&r), ["network", "network", "ok"], "{r}");
    let message = r[0]["message"].as_str().unwrap_or_default();
    assert!(message.contains("primario"), "{message}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(trap.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn mongo_bridge_cuts_oversized_reply() {
    // In chiaro il ponte legge l'header di ogni risposta: un messaggio
    // annunciato oltre il conto dell'operazione (5 MiB contro 4) chiude la
    // connessione prima che il driver riservi il buffer → `network`; la
    // prossima operazione riapre.
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let me = format!("{MEMBER}:{port}");
    let (port, _) = fake_tcp_at(port, hello_doc(true, &me, &[&me], &me), Some(5 << 20)).await;
    let ops = r#"
      () => db.find("crm", "clienti", {}),
      () => db.count("crm", "clienti", {}),
    "#;
    let run = hostile_run(ops, port, &[(GRANT, SECRET_ID, "")]).await;
    let (r, outcome) = tokio::time::timeout(Duration::from_secs(30), run.results())
        .await
        .expect("corsa ferma");
    assert_eq!(codes(&r), ["network", "ok"], "{r}");
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("network"));
    // Chiusa all'header, non alla fine del passo.
    assert!(
        outcome.record.db[0].duration_ms < 2_000,
        "{}",
        outcome.record.db[0].duration_ms
    );
}

/// Un finto `mongod` ostile su TCP alla porta `port` (il `me`
/// dell'`hello` la contiene): ogni connessione servita da [`fake_mongod`];
/// conta le connessioni accettate.
async fn fake_tcp_at(port: u16, hello: Document, oversize: Option<i32>) -> (u16, Arc<AtomicUsize>) {
    let tcp = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = accepted.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = tcp.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(fake_mongod(stream, hello.clone(), oversize));
        }
    });
    (port, accepted)
}
