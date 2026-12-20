//! Database degli script su MySQL e MariaDB, con `muspell` vero (Task 8 del
//! piano dei database).
//!
//! Le istanze vengono dal pool `packaging/dev/db-pool.sh`: MySQL 8.4 con
//! `caching_sha2_password` e TLS sul certificato di prova per
//! `db.yggdrasil.test`, MariaDB 11.4. Ogni test crea un utente proprio (così
//! connessioni e query si guardano per utente) e lo cancella alla fine. I
//! nomi di prova li risolve la politica dei test verso `127.0.0.1`: nessuna
//! risoluzione vera. Senza docker i test falliscono.

use crate::config_v1::capture_logs;
use crate::script_port::{NoDbAudit, data_dir, muspell, probed, wait_for};

use std::collections::HashMap;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde_json::{Value, json};
use yggdrasil_heimdall::ports::{
    ScriptFailure, ScriptOrigin, ScriptOutcome, ScriptPort, ScriptRun, SecretPort,
};
use yggdrasil_heimdall::scripts::{Script, code_sha256};
use yggdrasil_server::flows::script_port::{ScriptSource, ServerScripts};
use yggdrasil_server::scripts::db::audit::DbAuditSink;
use yggdrasil_server::scripts::db::own_mongo;
use yggdrasil_server::scripts::exec::ExecApprovalSource;
use yggdrasil_server::webhooks::WebhooksShared;
use yggdrasil_server::webhooks::net::DestinationPolicy;
use yggdrasil_testkit::db::{DbServer, TLS_NAME, TestEngine};
use yggdrasil_vault::{SecretKind, SecretValue};
use yggdrasil_wire::scripts::{ApprovalStatus, DatabaseGrant, Language, NetworkGrant, Scheme};
use zeroize::Zeroizing;

const GRANT: &str = "crm";
const SECRET_ID: &str = "6760a1b2c3d4e5f6071829b1";
const STEP: Duration = Duration::from_secs(10);
/// Un altro nome che la politica dei test risolve nel loopback: non è nel
/// certificato del pool.
const WRONG_NAME: &str = "altro.yggdrasil.test";
/// Deve coincidere con `MYSQL_SOCKET` di `packaging/dev/db-pool.sh`: il
/// percorso che il server annuncia in `@@socket`.
const MYSQL_SOCKET: &str = "/tmp/yggdrasil-test-db-mysql.sock";

// -------------------------------------------------------------- database ----

fn container(engine: TestEngine) -> String {
    format!("yggdrasil-test-db-{}", engine.name())
}

/// SQL come amministratore nel container (da stdin, così `DELIMITER`
/// funziona): l'uscita o l'errore.
fn run_admin(engine: TestEngine, database: &str, sql: &str) -> Result<String, String> {
    let client = match engine {
        TestEngine::Mariadb => r#"MYSQL_PWD="$MARIADB_ROOT_PASSWORD" mariadb -uroot -N -B "$1""#,
        _ => r#"MYSQL_PWD="$MYSQL_ROOT_PASSWORD" mysql -uroot -N -B "$1""#,
    };
    let mut child = Command::new("docker")
        .args([
            "exec",
            "-i",
            &container(engine),
            "sh",
            "-c",
            client,
            "sh",
            database,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(sql.as_bytes())
        .map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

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

/// Un database di prova con un utente proprio che vi può tutto.
struct My {
    engine: TestEngine,
    server: DbServer,
    user: String,
    password: String,
}

impl My {
    fn new(engine: TestEngine) -> My {
        My::with_password(engine, "Pw-semplice-91c4")
    }

    fn with_password(engine: TestEngine, password: &str) -> My {
        let server = DbServer::get(engine);
        let tail: String = server
            .database()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let user = format!("u{}", &tail[tail.len().saturating_sub(20)..]);
        let plugin = match engine {
            TestEngine::Mysql => " WITH caching_sha2_password",
            _ => "",
        };
        let my = My {
            engine,
            server,
            user,
            password: password.to_string(),
        };
        my.admin(
            "mysql",
            &format!(
                "CREATE USER '{u}'@'%' IDENTIFIED{plugin} BY '{p}'; \
                 GRANT ALL ON `{d}`.* TO '{u}'@'%';",
                u = my.user,
                p = password.replace('\'', "''"),
                d = my.db()
            ),
        );
        my
    }

    fn db(&self) -> &str {
        self.server.database()
    }

    fn admin(&self, database: &str, sql: &str) -> String {
        run_admin(self.engine, database, sql)
            .unwrap_or_else(|e| panic!("SQL di amministrazione non riuscito: {sql}: {e}"))
    }

    /// SQL come amministratore nel database di prova.
    fn setup(&self, sql: &str) {
        self.admin(self.db(), sql);
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    /// La stringa di connessione verso `host` con `ssl-mode`.
    fn uri(&self, host: &str, mode: &str) -> String {
        let scheme = match self.engine {
            TestEngine::Mariadb => "mariadb",
            _ => "mysql",
        };
        format!(
            "{scheme}://{}:{}@{host}:{}/{}?ssl-mode={mode}",
            self.user,
            encode(&self.password),
            self.port(),
            self.db()
        )
    }

    fn rows_of(&self, table: &str) -> String {
        self.admin(
            self.db(),
            &format!("SELECT coalesce(group_concat(id ORDER BY id), '') FROM {table}"),
        )
    }

    /// Query dell'utente di prova in corso sul server con `like` nel testo.
    fn running(&self, like: &str) -> i64 {
        self.admin(
            "mysql",
            &format!(
                "SELECT count(*) FROM information_schema.PROCESSLIST \
                 WHERE USER = '{}' AND COMMAND IN ('Query', 'Execute') AND INFO LIKE '%{like}%'",
                self.user
            ),
        )
        .parse()
        .unwrap()
    }

    /// Connessioni dell'utente di prova aperte sul server.
    fn sessions(&self) -> i64 {
        self.admin(
            "mysql",
            &format!(
                "SELECT count(*) FROM information_schema.PROCESSLIST WHERE USER = '{}'",
                self.user
            ),
        )
        .parse()
        .unwrap()
    }
}

impl Drop for My {
    fn drop(&mut self) {
        // Errore ignorato: il pool sta su tmpfs e i nomi sono casuali.
        let _ = run_admin(
            self.engine,
            "mysql",
            &format!("DROP USER IF EXISTS '{}'@'%'", self.user),
        );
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

/// Audit di prova: registra i soggetti.
#[derive(Default)]
struct RecAudit {
    entries: Mutex<Vec<(String, String)>>,
}

impl DbAuditSink for RecAudit {
    fn record<'a>(
        &'a self,
        _tenant: &'a str,
        user: &'a str,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<(), ()>> {
        Box::pin(async move {
            self.entries
                .lock()
                .unwrap()
                .push((user.to_string(), subject.to_string()));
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

/// Politica dei test: loopback ammesso in chiaro, la radice di prova solo
/// se data, i nomi di prova verso `127.0.0.1`.
fn webhooks(ca: Option<Vec<u8>>) -> WebhooksShared {
    let shared = WebhooksShared::default();
    shared.set_policy(DestinationPolicy {
        allow_loopback: true,
        extra_root_pem: ca.map(Arc::new),
        lookup: Some(Arc::new(|name: &str| {
            [TLS_NAME, WRONG_NAME]
                .contains(&name)
                .then(|| vec![IpAddr::V4(Ipv4Addr::LOCALHOST)])
        })),
        ..DestinationPolicy::default()
    });
    shared
}

fn script(code: &str, language: Language, host: &str, port: u16) -> Script {
    let now = DateTime::now();
    Script {
        id: ObjectId::new(),
        name: "prova db".to_string(),
        description: String::new(),
        language,
        code: code.to_string(),
        code_sha256: code_sha256(code),
        revision: 1,
        network: vec![NetworkGrant {
            host: host.to_string(),
            scheme: Scheme::Mysql,
            port: Some(port),
        }],
        credentials: Vec::new(),
        exec: Vec::new(),
        databases: vec![DatabaseGrant {
            name: GRANT.to_string(),
            secret_id: SECRET_ID.to_string(),
            hosts: vec![host.to_string()],
        }],
        unchecked: false,
        created_at: now,
        updated_at: now,
        updated_by: "test".to_string(),
    }
}

struct Run {
    _data: tempfile::TempDir,
    port: ServerScripts,
    script: Script,
    step: Duration,
}

struct Opts {
    host: &'static str,
    mode: &'static str,
    test_root: bool,
    language: Language,
    audit: Arc<dyn DbAuditSink>,
    uri: Option<String>,
    step: Duration,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            host: TLS_NAME,
            mode: "disabled",
            test_root: true,
            language: Language::Javascript,
            audit: Arc::new(NoDbAudit),
            uri: None,
            step: STEP,
        }
    }
}

async fn prepare(my: &My, code: &str, opts: Opts) -> Run {
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    own_mongo::set(&shared, vec![("10.200.0.1".parse().unwrap(), 27017)]);
    let s = script(code, opts.language, opts.host, my.port());
    let uri = opts.uri.unwrap_or_else(|| my.uri(opts.host, opts.mode));
    let ca = opts.test_root.then(|| my.server.ca_pem());
    let port = ServerScripts {
        tenant: "acme".to_string(),
        scripts: shared,
        source: Arc::new(OneScript(s.clone())),
        secrets: Arc::new(DbSecrets(HashMap::from([(
            SECRET_ID.to_string(),
            (SecretKind::Database, uri),
        )]))),
        webhooks: webhooks(ca),
        approvals: Arc::new(NoApprovals),
        timezone: "Europe/Rome".to_string(),
        audit: opts.audit,
    };
    Run {
        _data: data,
        port,
        script: s,
        step: opts.step,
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
/// `{ok}` oppure `{err, message, index, sqlstate}`.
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
      out.push({{ err: e.code, message: e.message, index: e.index, sqlstate: e.sqlstate }});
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
async fn mysql_read_and_write() {
    let my = My::new(TestEngine::Mysql);
    my.setup(
        "CREATE TABLE clienti (id int AUTO_INCREMENT PRIMARY KEY, nome text, telefono text, \
         scaduto bool); CREATE TABLE chiamate (cliente_id int, ora timestamp); \
         INSERT INTO clienti (nome, telefono, scaduto) VALUES ('Rossi', '3990001122', true);",
    );
    let code = r#"function main(vars) {
  const r = db.query("crm", "SELECT id, nome, scaduto FROM clienti WHERE telefono = ?",
    [vars["caller.number"]], { max_rows: 1 });
  const c = r.rows[0];
  const w = db.execute("crm", "INSERT INTO chiamate (cliente_id, ora) VALUES (?, now())", [c.id]);
  return { vars: { r: JSON.stringify({ q: r, w: w, frozen: Object.isFrozen(r.rows[0]) }) } };
}"#;
    let audit = Arc::new(RecAudit::default());
    let run = prepare(
        &my,
        code,
        Opts {
            audit: audit.clone(),
            ..Opts::default()
        },
    )
    .await;
    let (r, outcome) = run.results().await;
    assert_eq!(
        r["q"],
        json!({
            "columns": [
                { "name": "id", "type": "int" },
                { "name": "nome", "type": "text" },
                { "name": "scaduto", "type": "int" }
            ],
            "rows": [{ "id": 1, "nome": "Rossi", "scaduto": 1 }],
            "truncated": false
        })
    );
    assert_eq!(r["w"], json!({ "affected": 1 }));
    assert_eq!(r["frozen"], json!(true));
    assert_eq!(my.admin(my.db(), "SELECT count(*) FROM chiamate"), "1");
    // Audit della scrittura con il motore e l'host della stringa.
    let entries = audit.entries.lock().unwrap().clone();
    assert_eq!(entries.len(), 1);
    assert!(
        entries[0].1.starts_with(&format!(
            "prova db db crm mysql {TLS_NAME}:{}/{} execute INSERT sha ",
            my.port(),
            my.db()
        )),
        "{}",
        entries[0].1
    );
    assert_eq!(outcome.record.db[0].engine, "mysql");
}

#[tokio::test]
async fn mariadb_read_and_write() {
    let my = My::new(TestEngine::Mariadb);
    my.setup(
        "CREATE TABLE clienti (id int AUTO_INCREMENT PRIMARY KEY, nome text, telefono text); \
         CREATE TABLE chiamate (id int); \
         INSERT INTO clienti (nome, telefono) VALUES ('Bianchi', '3990001122');",
    );
    let code = r#"import json

def main(vars):
    r = db.query("crm", "SELECT id, nome FROM clienti WHERE telefono = ?",
                 [vars["caller.number"]], max_rows=1)
    c = r.rows[0]
    w = db.execute("crm", "INSERT INTO chiamate (id) VALUES (?)", [c["id"]])
    try:
        db.query("crm", "SELECT * FROM tabella_che_non_esiste")
        bad = "no"
    except DbError as e:
        bad = e.code + ":" + str(e.sqlstate)
    try:
        db.query("crm", "INSERT INTO chiamate (id) VALUES (9)")
        ro = "no"
    except DbError as e:
        ro = e.code
    return {"vars": {"r": json.dumps({"nome": c["nome"], "affected": w.affected,
                                      "truncated": r.truncated, "bad": bad, "ro": ro})}}
"#;
    let run = prepare(
        &my,
        code,
        Opts {
            language: Language::Python,
            // MariaDB 11.4 offre TLS con un certificato suo: «se offerto».
            mode: "preferred",
            ..Opts::default()
        },
    )
    .await;
    let (r, _) = run.results().await;
    assert_eq!(
        r,
        json!({ "nome": "Bianchi", "affected": 1, "truncated": false,
                "bad": "database:42S02", "ro": "invalid_request" })
    );
    assert_eq!(my.rows_of("chiamate"), "1");
}

#[tokio::test]
async fn mysql_batch_rolls_back_at_index() {
    let my = My::new(TestEngine::Mysql);
    my.setup("CREATE TABLE t (id int PRIMARY KEY)");
    let ops = r#"
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (?)", params: [1] },
        { sql: "INSERT INTO t VALUES (?)", params: [2] },
        { sql: "INSERT INTO t VALUES (?)", params: [1] },
      ]),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (?)", params: [5] },
        { sql: "UPDATE t SET id = 6 WHERE id = ?", params: [5] },
      ]),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (?)", params: [7] },
        { sql: "INSERT INTO t VALUES (?)", params: [] },
      ]),
    "#;
    let run = prepare(&my, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(r[0]["err"], "database");
    assert_eq!(r[0]["index"], 2);
    assert_eq!(r[0]["sqlstate"], "23000");
    assert_eq!(r[1]["ok"], json!({ "affected": [1, 1] }));
    assert_eq!(r[2]["err"], "invalid_request", "{r}");
    assert_eq!(r[2]["index"], 1);
    assert_eq!(my.rows_of("t"), "6");
}

#[tokio::test]
async fn mysql_types_column_by_column() {
    let my = My::new(TestEngine::Mysql);
    my.setup(
        "CREATE TABLE tipi (b bit(1), flag tinyint(1), small smallint, big bigint unsigned, \
         f float, d double, dec_ decimal(10,2), t varchar(20), c char(3), \
         e enum('felice','triste'), bin varbinary(8), j json, dt date, tm time, \
         lungo time, ts datetime(6), tz timestamp(3), y year, n int); \
         SET time_zone = '+00:00'; \
         INSERT INTO tipi VALUES (b'1', 1, -32768, 18446744073709551615, 1.1, 1.5, 12.30, \
         'testo', 'x', 'felice', x'ff0010', '{\"a\": [1, \"x\"]}', '2026-12-19', \
         '10:20:30', '-838:59:59', '2026-12-19 10:20:30.5', '2026-12-19 10:20:30.25', \
         2026, NULL);",
    );
    let ops = r#"
      () => db.query("crm", "SELECT b, flag, small, big, 9007199254740991 AS safe, f, d, dec_, t, c, e, bin, j, dt, tm, lungo, ts, tz, y, n FROM tipi"),
      () => db.query("crm", "SELECT 1 AS a, 2 AS a"),
      () => db.query("crm", "SELECT ST_GeomFromText('POINT(1 1)') AS geo"),
      () => db.query("crm", "SELECT ? AS testo, ? AS intero, ? AS vero, ? AS doc", ["x", 9007199254740991, true, { "k": 1 }]),
    "#;
    let run = prepare(&my, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    let ok = &r[0]["ok"];
    let types: Vec<String> = ok["columns"]
        .as_array()
        .unwrap_or_else(|| panic!("{r}"))
        .iter()
        .map(|c| {
            format!(
                "{}:{}",
                c["name"].as_str().unwrap(),
                c["type"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        types,
        [
            "b:bool",
            "flag:int",
            "small:int",
            "big:int",
            "safe:int",
            "f:float",
            "d:float",
            "dec_:decimal",
            "t:text",
            "c:text",
            "e:text",
            "bin:binary",
            "j:json",
            "dt:date",
            "tm:time",
            "lungo:time",
            "ts:datetime",
            "tz:datetime_tz",
            "y:int",
            "n:int"
        ]
    );
    assert_eq!(
        ok["rows"][0],
        json!({
            "b": true, "flag": 1, "small": -32768, "big": "18446744073709551615",
            "safe": 9_007_199_254_740_991_i64, "f": 1.1, "d": 1.5, "dec_": "12.30",
            "t": "testo", "c": "x", "e": "felice", "bin": "/wAQ", "j": { "a": [1, "x"] },
            "dt": "2026-12-19", "tm": "10:20:30", "lungo": "-838:59:59",
            "ts": "2026-12-19T10:20:30.500000", "tz": "2026-12-19T10:20:30.250000Z",
            "y": 2026, "n": null
        })
    );
    assert_eq!(r[1]["err"], "invalid_request");
    assert!(
        r[1]["message"]
            .as_str()
            .unwrap()
            .contains("colonne con lo stesso nome: usa un alias")
    );
    assert_eq!(r[2]["err"], "unsupported_type");
    assert!(r[2]["message"].as_str().unwrap().contains("geo"), "{r}");
    assert_eq!(
        r[3]["ok"]["rows"][0],
        json!({ "testo": "x", "intero": 9_007_199_254_740_991_i64, "vero": 1, "doc": "{\"k\":1}" })
    );
}

// ---------------------------------------------------------- sola lettura ----

/// Tabella `t` e procedure che scrivono: `scrivi` dopo un `COMMIT`, `aperta`
/// in una transazione in scrittura esplicita (vale più della sessione),
/// `furba` in autocommit dopo aver rimesso la sessione in scrittura (il
/// `ROLLBACK` non la annulla: la ferma solo la lista delle parole).
const WRITERS: &str = "CREATE TABLE t (id int);\n\
     DELIMITER //\n\
     CREATE PROCEDURE scrivi() BEGIN COMMIT; INSERT INTO t VALUES (99); END //\n\
     CREATE PROCEDURE aperta() BEGIN START TRANSACTION READ WRITE; \
       INSERT INTO t VALUES (96); END //\n\
     CREATE PROCEDURE furba() BEGIN COMMIT; SET SESSION TRANSACTION READ WRITE; \
       INSERT INTO t VALUES (98); END //\n\
     DELIMITER ;\n";

#[tokio::test]
async fn mysql_query_write_is_read_only() {
    for engine in [TestEngine::Mysql, TestEngine::Mariadb] {
        let my = My::new(engine);
        my.setup(WRITERS);
        let ops = r##"
          () => db.query("crm", "INSERT INTO t VALUES (1)"),
          () => db.query("crm", "CREATE TABLE fuga (a int)"),
          () => db.query("crm", "CALL scrivi()"),
          () => db.query("crm", "CALL aperta()"),
          () => db.query("crm", "/*!50000 CALL aperta() */ SELECT 1"),
          () => db.query("crm", "\x0BCALL aperta()"),
          () => db.query("crm", "--\x01x\nCALL aperta()"),
          () => db.query("crm", "CALL furba()"),
          () => db.query("crm", "#\rSELECT\nCALL furba()"),
          () => db.query("crm", "-- x\rSELECT\nCALL furba()"),
          () => db.query("crm", "SET SESSION TRANSACTION READ WRITE"),
          () => db.query("crm", "SELECT 1; INSERT INTO t VALUES (2)"),
          () => db.query("crm", "SELECT ? AS a, :b AS b", [1, 2]),
          () => db.query("crm", "WITH x AS (SELECT 1) SELECT count(*) AS n FROM t"),
        "##;
        let audit = Arc::new(RecAudit::default());
        let run = prepare(
            &my,
            &js(ops, ALL),
            Opts {
                audit: audit.clone(),
                ..Opts::default()
            },
        )
        .await;
        let (r, outcome) = run.results().await;
        assert_eq!(
            codes(&r),
            [
                "invalid_request",
                "invalid_request",
                "invalid_request",
                "invalid_request",
                "invalid_request",
                "invalid_request",
                "invalid_request",
                "invalid_request",
                "invalid_request",
                "invalid_request",
                "invalid_request",
                "database",
                "invalid_request",
                "ok"
            ],
            "{engine:?}: {r}"
        );
        assert!(
            r[3]["message"]
                .as_str()
                .unwrap()
                .contains("query ammette solo letture"),
            "{r}"
        );
        assert!(r[12]["message"].as_str().unwrap().contains(":nome"), "{r}");
        assert_eq!(r[13]["ok"]["rows"], json!([{ "n": 0 }]));
        // Nessuna scrittura; le parole rifiutate non aprono connessioni.
        assert_eq!(my.rows_of("t"), "", "{engine:?}");
        assert_eq!(
            my.admin(
                my.db(),
                "SELECT count(*) FROM information_schema.tables WHERE table_name = 'fuga'"
            ),
            "0"
        );
        assert_eq!(outcome.record.db.len(), 14);
        // Le letture non vanno nell'audit.
        assert!(audit.entries.lock().unwrap().is_empty());
    }
}

/// Difesa a valle di `query`, con il controllo delle parole saltato (solo
/// nei test): ciò che un enunciato scrive si annulla sempre.
#[tokio::test]
async fn mysql_query_rolls_back_what_slips() {
    yggdrasil_server::scripts::db::bypass_mysql_keyword_check(true);
    for engine in [TestEngine::Mysql, TestEngine::Mariadb] {
        let my = My::new(engine);
        my.setup(WRITERS);
        let ops = r#"
          () => db.query("crm", "CALL aperta()"),
          () => db.query("crm", "INSERT INTO t VALUES (1)"),
          () => db.query("crm", "SELECT count(*) AS n FROM t"),
        "#;
        let run = prepare(&my, &js(ops, ALL), Opts::default()).await;
        let (r, _) = run.results().await;
        // La procedura chiude la transazione in sola lettura e ne apre una
        // in scrittura: il segnaposto sparito lo dice, il `ROLLBACK` annulla.
        assert_eq!(
            codes(&r),
            ["read_only", "read_only", "ok"],
            "{engine:?}: {r}"
        );
        assert_eq!(r[2]["ok"]["rows"], json!([{ "n": 0 }]));
        assert_eq!(my.rows_of("t"), "", "{engine:?}");
    }
    yggdrasil_server::scripts::db::bypass_mysql_keyword_check(false);
}

#[tokio::test]
async fn mysql_transaction_control_is_refused() {
    let my = My::new(TestEngine::Mysql);
    my.setup(
        "CREATE TABLE t (id int);\n\
         DELIMITER //\n\
         CREATE PROCEDURE apri() BEGIN START TRANSACTION; INSERT INTO t VALUES (97); END //\n\
         CREATE PROCEDURE ricomincia() BEGIN COMMIT; START TRANSACTION; END //\n\
         DELIMITER ;\n",
    );
    let ops = r##"
      () => db.execute("crm", "BEGIN"),
      () => db.execute("crm", "/* nota */ COMMIT"),
      () => db.execute("crm", "SET autocommit = 0"),
      () => db.execute("crm", "LOCK TABLES t WRITE"),
      () => db.execute("crm", "INSERT INTO t /*!50000 VALUES (1) */"),
      () => db.batch("crm", [{ sql: "INSERT INTO t VALUES (2)", params: [] },
                             { sql: "-- fine\nROLLBACK", params: [] }]),
      () => db.execute("crm", "UPDATE t SET id = 5; COMMIT"),
      () => db.execute("crm", "INSERT INTO t VALUES (3); DROP TABLE t"),
      () => db.execute("crm", "CALL apri()"),
      () => db.execute("crm", ";COMMIT"),
      () => db.execute("crm", "-- x\rROLLBACK"),
      () => db.execute("crm", "#x\rCOMMIT"),
      () => db.execute("crm", "\x0BCOMMIT"),
      () => db.execute("crm", "--\x01x\nCOMMIT"),
      () => db.execute("crm", "SET completion_type = 1"),
      () => db.batch("crm", [{ sql: "INSERT INTO t VALUES (30)", params: [] },
                             { sql: "#\rINSERT\nCOMMIT", params: [] }]),
      () => db.batch("crm", [{ sql: "INSERT INTO t VALUES (10)", params: [] },
                             { sql: "CALL ricomincia()", params: [] },
                             { sql: "INSERT INTO t VALUES (11)", params: [] }]),
      () => db.execute("crm", "INSERT INTO t VALUES (4)"),
    "##;
    let audit = Arc::new(RecAudit::default());
    let run = prepare(
        &my,
        &js(ops, ALL),
        Opts {
            audit: audit.clone(),
            ..Opts::default()
        },
    )
    .await;
    let (r, outcome) = run.results().await;
    assert_eq!(
        codes(&r),
        [
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "database",
            "database",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "ok"
        ],
        "{r}"
    );
    assert_eq!(r[5]["index"], 1);
    // La procedura del `batch` sfugge al controllo della parola (`CALL`) e
    // chiude la transazione: il controllo dopo l'enunciato lo vede, il resto
    // non parte. La riga 10 l'ha già confermata la procedura (limite noto).
    assert_eq!(r[16]["index"], 1);
    assert_eq!(r[15]["index"], 1);
    assert!(
        r[0]["message"]
            .as_str()
            .unwrap()
            .contains("controllo delle transazioni non ammesso"),
        "{r}"
    );
    // Nulla scritto, salvo la riga 10 e l'ultimo `execute` (la transazione
    // lasciata aperta dalla procedura è annullata; la connessione riaperta).
    assert_eq!(my.rows_of("t"), "4,10");
    // Nell'audit solo le scritture arrivate al server dopo i controlli.
    assert_eq!(audit.entries.lock().unwrap().len(), 3);
    assert_eq!(outcome.record.db.len(), 18);
}

// ------------------------------------------------------- tempo e caduta ----

#[tokio::test]
async fn mysql_timeout_with_sleep() {
    let my = My::new(TestEngine::Mysql);
    let ops = r#"
      () => db.query("crm", "SELECT SLEEP(10) AS s", [], { timeout_ms: 1000 }),
      () => db.query("crm", "SELECT 2 AS due"),
    "#;
    let started = Instant::now();
    let run = prepare(&my, &js(ops, ALL), Opts::default()).await;
    let (r, outcome) = run.results().await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(codes(&r), ["timeout", "ok"]);
    assert_eq!(r[1]["ok"]["rows"], json!([{ "due": 2 }]));
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("timeout"));
    // `KILL QUERY` sulla seconda connessione: la `SLEEP` sparisce.
    assert!(
        wait_for(|| my.running("SLEEP") == 0, Duration::from_secs(2)).await,
        "SLEEP ancora in corso"
    );

    // Ogni tempo scaduto chiude la connessione: la riapertura conta.
    let one = r#"() => db.query("crm", "SELECT SLEEP(5)", [], { timeout_ms: 300 })"#;
    let ops = [one; 5].join(",");
    let run = prepare(&my, &js(&ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(
        codes(&r),
        ["timeout", "timeout", "timeout", "timeout", "limit"]
    );
}

#[tokio::test]
async fn mysql_timeout_beyond_step_left_cancels() {
    let my = My::new(TestEngine::Mysql);
    // `timeout_ms` oltre il tempo rimasto del passo: vale il passo (meno
    // 100 ms) e la query si annulla sul server lo stesso.
    let ops = r#"() => db.query("crm", "SELECT SLEEP(30) AS s", [], { timeout_ms: 30000 })"#;
    let run = prepare(
        &my,
        &js(ops, ALL),
        Opts {
            step: Duration::from_secs(3),
            ..Opts::default()
        },
    )
    .await;
    let started = Instant::now();
    // Il passo può finire subito dopo la risposta `timeout`: conta che la
    // corsa finisca entro il passo e che la query sparisca dal server.
    let _ = run.go().await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(
        wait_for(|| my.running("SLEEP") == 0, Duration::from_secs(2)).await,
        "SLEEP ancora in corso"
    );
}

#[tokio::test]
async fn mysql_connections_closed_on_mediator_drop() {
    let my = My::new(TestEngine::Mysql);
    let code = r#"function main(vars) {
  db.query("crm", "SELECT SLEEP(30)", [], { timeout_ms: 30000 });
  return { vars: {} };
}"#;
    let run = prepare(&my, code, Opts::default()).await;
    let dropped = tokio::time::timeout(Duration::from_millis(1500), run.go()).await;
    assert!(dropped.is_err(), "la corsa doveva essere ancora in corso");
    assert!(
        wait_for(|| my.sessions() == 0, Duration::from_secs(3)).await,
        "connessioni dell'utente ancora aperte dopo la caduta"
    );
}

// -------------------------------------------------------------- segreti ----

#[tokio::test]
async fn mysql_echo_password_is_masked() {
    // §20.3: password e stringa mascherate ovunque nei testi; nei dati solo
    // una cella uguale per intero; l'utente solo nei testi, mai nei dati.
    let logs = capture_logs();
    let password = "Pw@:/%x-eco-7b21";
    let my = My::with_password(TestEngine::Mysql, password);
    my.setup(&format!(
        "CREATE TABLE eco (testo text); CREATE TABLE unico (v varchar(64) PRIMARY KEY); \
         INSERT INTO eco VALUES ('{password}'), ('{}'), ('prima {password} dopo'), ('{}');",
        encode(password),
        my.user
    ));
    // Le `vars` restituite passano per la maschera della rete: le prove sui
    // dati si fanno dentro lo script (lunghezze).
    let ops = r#"
      () => db.query("crm", "SELECT testo FROM eco"),
      () => {
        const u = db.query("crm", "SELECT testo FROM eco").rows[3].testo;
        log.info("utente " + u);
        db.execute("crm", "INSERT INTO unico VALUES (?)", [u]);
        return db.execute("crm", "INSERT INTO unico VALUES (?)", [u]);
      },
      () => {
        const t = db.query("crm", "SELECT testo FROM eco").rows[2].testo;
        log.info("riga " + t);
        db.execute("crm", "INSERT INTO unico VALUES (?)", [t]);
        return db.execute("crm", "INSERT INTO unico VALUES (?)", [t]);
      },
    "#;
    let keep = "(x) => x.rows.map((r) => r.testo.length)";
    let run = prepare(&my, &js(ops, keep), Opts::default()).await;
    let (r, outcome) = run.results().await;
    // Uguale alla password (com'è e codificata) → `***`; la riga che la
    // contiene resta intera; l'utente arriva com'è.
    assert_eq!(r[0]["ok"], json!([3, 3, 27, my.user.len()]));
    // Nei messaggi d'errore (chiave doppia: il valore ritorna nel testo del
    // server) utente e password sono mascherati.
    assert_eq!(codes(&r)[1..], ["database", "database"]);
    let m1 = r[1]["message"].as_str().unwrap();
    assert!(m1.contains("'***'") && !m1.contains(&my.user), "{m1}");
    let m2 = r[2]["message"].as_str().unwrap();
    assert!(m2.contains("prima *** dopo"), "{m2}");
    let text = serde_json::to_string(&outcome.record).unwrap();
    assert!(text.contains("utente ***"), "{text}");
    assert!(text.contains("riga prima *** dopo"), "{text}");
    let log = logs.text();
    for secret in [password, encode(password).as_str(), my.user.as_str()] {
        assert!(!text.contains(secret), "{secret} nel registro: {text}");
        assert!(!log.contains(secret), "{secret} nel log");
    }
}

#[tokio::test]
async fn mysql_auth_failure_is_auth() {
    let logs = capture_logs();
    let my = My::new(TestEngine::Mysql);
    let wrong = format!(
        "mysql://{}:{}@{TLS_NAME}:{}/{}?ssl-mode=disabled",
        my.user,
        "Password-Sbagliata-55",
        my.port(),
        my.db()
    );
    let ops = r#"
      () => db.query("crm", "SELECT 1 AS x"),
      () => db.execute("crm", "INSERT INTO t VALUES (1)"),
    "#;
    let run = prepare(
        &my,
        &js(ops, ALL),
        Opts {
            uri: Some(wrong.clone()),
            ..Opts::default()
        },
    )
    .await;
    let (r, outcome) = run.results().await;
    assert_eq!(codes(&r), ["auth", "auth"]);
    assert_eq!(
        r[0]["message"],
        "operazione sul database non riuscita: auth"
    );
    assert!(r[0]["sqlstate"].is_null());
    assert!(outcome.record.db.iter().all(|op| op.message.is_none()));
    let record = serde_json::to_string(&outcome.record).unwrap();
    let log = logs.text();
    for secret in [wrong.as_str(), "Password-Sbagliata-55", my.user.as_str()] {
        assert!(!record.contains(secret), "{secret} nel registro");
        assert!(!log.contains(secret), "{secret} nel log");
    }
    assert!(!log.contains("Access denied"), "testo del driver nel log");

    // Stringa senza utente: `invalid_secret` prima di connettersi.
    let anonymous = format!(
        "mysql://{TLS_NAME}:{}/{}?ssl-mode=disabled",
        my.port(),
        my.db()
    );
    let run = prepare(
        &my,
        &js(r#"() => db.query("crm", "SELECT 1")"#, ALL),
        Opts {
            uri: Some(anonymous),
            ..Opts::default()
        },
    )
    .await;
    assert_eq!(codes(&run.results().await.0), ["invalid_secret"]);
}

// ------------------------------------------------------------------ TLS ----

/// Il cifrario della sessione (vuoto in chiaro).
const SSL: &str = r#"() => db.query("crm", "SHOW SESSION STATUS LIKE 'Ssl_cipher'")"#;

#[tokio::test]
async fn mysql_tls_name_is_the_real_host() {
    let my = My::new(TestEngine::Mysql);
    let keep = "(x) => x.rows[0].Value";
    let cases: [(&'static str, &'static str, bool, &str); 9] = [
        // Verifica completa sul nome vero con la radice di prova.
        (TLS_NAME, "verify_identity", true, "ok"),
        // Senza la radice di prova la catena non si verifica (radici
        // `webpki-roots` del driver).
        (TLS_NAME, "verify_identity", false, "tls"),
        // Stesso indirizzo, nome che non è nel certificato.
        (WRONG_NAME, "verify_identity", true, "tls"),
        // Indirizzo letterale: il nome è l'IP, non nel certificato.
        ("127.0.0.1", "verify_identity", true, "tls"),
        // `verify_ca`: catena sì, nome no.
        ("127.0.0.1", "verify_ca", true, "ok"),
        (WRONG_NAME, "verify_ca", true, "ok"),
        ("127.0.0.1", "verify_ca", false, "tls"),
        // `required`: cifrato, certificato non verificato.
        ("127.0.0.1", "required", false, "ok"),
        // `disabled`: in chiaro.
        ("127.0.0.1", "disabled", false, "ok"),
    ];
    for (host, mode, test_root, expected) in cases {
        let run = prepare(
            &my,
            &js(SSL, keep),
            Opts {
                host,
                mode,
                test_root,
                ..Opts::default()
            },
        )
        .await;
        let (r, _) = run.results().await;
        assert_eq!(codes(&r), [expected], "{host} {mode}: {r}");
        if expected == "ok" {
            let cipher = r[0]["ok"].as_str().unwrap_or_default();
            assert_eq!(!cipher.is_empty(), mode != "disabled", "{host} {mode}: {r}");
        }
    }
}

// ------------------------------------------------------------ socket Unix ----

#[tokio::test]
async fn mysql_never_uses_server_socket() {
    use mysql_async::prelude::Queryable;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let my = My::new(TestEngine::Mysql);
    assert_eq!(my.admin("mysql", "SELECT @@socket"), MYSQL_SOCKET);
    // Un ascoltatore sull'host allo stesso percorso che il server annuncia:
    // conta le connessioni e le chiude subito.
    let _ = std::fs::remove_file(MYSQL_SOCKET);
    let listener = tokio::net::UnixListener::bind(MYSQL_SOCKET).unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let seen = accepted.clone();
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            drop(stream);
        }
    });

    // Controllo della prova: il driver con le opzioni predefinite segue il
    // socket annunciato.
    let opts = mysql_async::OptsBuilder::default()
        .ip_or_hostname("127.0.0.1")
        .tcp_port(my.port())
        .user(Some(my.user.clone()))
        .pass(Some(my.password.clone()))
        .db_name(Some(my.db().to_string()));
    if let Ok(mut conn) = mysql_async::Conn::new(opts).await {
        let _ = conn.query_drop("SELECT 1").await;
        let _ = conn.disconnect().await;
    }
    assert!(
        accepted.load(Ordering::SeqCst) > 0,
        "il driver predefinito non ha provato il socket: la prova non vale"
    );

    // Gli script: mai il socket, qualunque operazione.
    accepted.store(0, Ordering::SeqCst);
    let ops = r#"
      () => db.query("crm", "SELECT 1 AS x"),
      () => db.query("crm", "SELECT 2 AS y"),
    "#;
    let run = prepare(&my, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(codes(&r), ["ok", "ok"]);
    assert_eq!(accepted.load(Ordering::SeqCst), 0, "connessione al socket");

    // `socket` e `prefer_socket` fra le opzioni: stringa non valida.
    for option in ["socket=/tmp/x.sock", "prefer_socket=true"] {
        let uri = format!(
            "mysql://{}:{}@{TLS_NAME}:{}/{}?{option}",
            my.user,
            encode(&my.password),
            my.port(),
            my.db()
        );
        let run = prepare(
            &my,
            &js(r#"() => db.query("crm", "SELECT 1")"#, ALL),
            Opts {
                uri: Some(uri),
                ..Opts::default()
            },
        )
        .await;
        assert_eq!(
            codes(&run.results().await.0),
            ["invalid_secret"],
            "{option}"
        );
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 0);
    task.abort();
    let _ = std::fs::remove_file(MYSQL_SOCKET);
}
