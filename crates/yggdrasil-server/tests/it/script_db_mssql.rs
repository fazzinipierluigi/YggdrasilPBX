//! Database degli script su SQL Server, con `muspell` vero (Task 9 del
//! piano dei database).
//!
//! L'istanza viene dal pool `packaging/dev/db-pool.sh`: SQL Server 2022 con
//! il TLS sul certificato di prova per `db.yggdrasil.test` (RSA, stessa CA),
//! cifratura non forzata. Ogni test crea un login proprio (così sessioni,
//! richieste e transazioni si guardano per login) e lo cancella alla fine.
//! I nomi di prova li risolve la politica dei test verso `127.0.0.1`:
//! nessuna risoluzione vera. Senza docker i test falliscono.
//!
//! Il reindirizzamento (`Routing` di Azure SQL) si prova con il test di
//! unità `mssql_routing_not_granted` di `scripts/db/mssql.rs`:
//! l'immagine del pool non sa reindirizzare.

use crate::config_v1::capture_logs;
use crate::script_port::{NoDbAudit, data_dir, muspell, probed, wait_for};

use std::collections::HashMap;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr};
use std::process::{Command, Stdio};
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
const CONTAINER: &str = "yggdrasil-test-db-mssql";

// -------------------------------------------------------------- database ----

/// SQL come `sa` nel container (da stdin, con `SET NOCOUNT ON`): l'uscita
/// senza intestazioni o l'errore.
fn run_admin(database: &str, sql: &str) -> Result<String, String> {
    let client = r#"/opt/mssql-tools18/bin/sqlcmd -C -b -h -1 -W -S 127.0.0.1 -U sa -P "$MSSQL_SA_PASSWORD" -d "$1""#;
    let mut child = Command::new("docker")
        .args(["exec", "-i", CONTAINER, "sh", "-c", client, "sh", database])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("SET NOCOUNT ON;\n{sql}\nGO\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ))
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

/// Un database di prova con un login proprio, `db_owner` del database.
struct Ms {
    server: DbServer,
    user: String,
    password: String,
}

impl Ms {
    fn new() -> Ms {
        Ms::with_password("Pw-semplice-91c4")
    }

    fn with_password(password: &str) -> Ms {
        let server = DbServer::get(TestEngine::Mssql);
        let tail: String = server
            .database()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let user = format!("u{}", &tail[tail.len().saturating_sub(20)..]);
        let ms = Ms {
            server,
            user,
            password: password.to_string(),
        };
        ms.admin(
            "master",
            &format!(
                "CREATE LOGIN [{u}] WITH PASSWORD = '{p}', CHECK_POLICY = OFF;\n\
                 GRANT VIEW SERVER STATE TO [{u}];\n\
                 USE [{d}];\nCREATE USER [{u}] FOR LOGIN [{u}];\n\
                 ALTER ROLE db_owner ADD MEMBER [{u}];",
                u = ms.user,
                p = password.replace('\'', "''"),
                d = ms.db()
            ),
        );
        ms
    }

    fn db(&self) -> &str {
        self.server.database()
    }

    fn admin(&self, database: &str, sql: &str) -> String {
        run_admin(database, sql)
            .unwrap_or_else(|e| panic!("SQL di amministrazione non riuscito: {sql}: {e}"))
    }

    /// SQL come amministratore nel database di prova.
    fn setup(&self, sql: &str) {
        self.admin(self.db(), sql);
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    /// La stringa di connessione verso `host` con le opzioni `options`.
    fn uri(&self, host: &str, options: &str) -> String {
        format!(
            "mssql://{}:{}@{host}:{}/{}?{options}",
            self.user,
            encode(&self.password),
            self.port(),
            self.db()
        )
    }

    fn rows_of(&self, table: &str) -> String {
        self.admin(
            self.db(),
            &format!(
                "SELECT ISNULL(STRING_AGG(CAST(id AS varchar(20)), ',') \
                 WITHIN GROUP (ORDER BY id), '') FROM {table}"
            ),
        )
    }

    fn count(&self, sql: &str) -> i64 {
        self.admin("master", sql).trim().parse().unwrap()
    }

    /// Richieste in corso del login con `like` nel testo.
    fn running(&self, like: &str) -> i64 {
        self.count(&format!(
            "SELECT count(*) FROM sys.dm_exec_requests r \
             JOIN sys.dm_exec_sessions s ON r.session_id = s.session_id \
             CROSS APPLY sys.dm_exec_sql_text(r.sql_handle) t \
             WHERE s.login_name = '{}' AND t.text LIKE '%{like}%'",
            self.user
        ))
    }

    /// Sessioni del login.
    fn sessions(&self) -> i64 {
        self.count(&format!(
            "SELECT count(*) FROM sys.dm_exec_sessions WHERE login_name = '{}'",
            self.user
        ))
    }

    /// Transazioni aperte nelle sessioni del login.
    fn open_transactions(&self) -> i64 {
        self.count(&format!(
            "SELECT count(*) FROM sys.dm_tran_session_transactions st \
             JOIN sys.dm_exec_sessions s ON st.session_id = s.session_id \
             WHERE s.login_name = '{}'",
            self.user
        ))
    }
}

impl Drop for Ms {
    fn drop(&mut self) {
        // Errore ignorato: il database si cancella con il `DbServer`.
        let _ = run_admin(
            "master",
            &format!(
                "DECLARE @k nvarchar(max) = N'';\n\
                 SELECT @k = @k + N'KILL ' + CAST(session_id AS nvarchar(10)) + N';' \
                 FROM sys.dm_exec_sessions WHERE login_name = '{u}';\n\
                 EXEC (@k);\nDROP LOGIN [{u}];",
                u = self.user
            ),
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
            scheme: Scheme::Mssql,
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
    options: &'static str,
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
            options: "encrypt=true",
            test_root: true,
            language: Language::Javascript,
            audit: Arc::new(NoDbAudit),
            uri: None,
            step: STEP,
        }
    }
}

async fn prepare(ms: &Ms, code: &str, opts: Opts) -> Run {
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    own_mongo::set(&shared, vec![("10.200.0.1".parse().unwrap(), 27017)]);
    let s = script(code, opts.language, opts.host, ms.port());
    let uri = opts.uri.unwrap_or_else(|| ms.uri(opts.host, opts.options));
    let ca = opts.test_root.then(|| ms.server.ca_pem());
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
/// `{ok}` oppure `{err, message, index, sqlstate}`. Con `spin_ms` lo script
/// resta vivo (connessioni aperte) per quel tempo dopo le operazioni.
fn js_spin(ops: &str, keep: &str, spin_ms: u64) -> String {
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
  const end = Date.now() + {spin_ms};
  while (Date.now() < end) {{}}
  return {{ vars: {{ r: JSON.stringify(out) }} }};
}}"#
    )
}

fn js(ops: &str, keep: &str) -> String {
    js_spin(ops, keep, 0)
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
async fn mssql_read_and_write() {
    let ms = Ms::new();
    ms.setup(
        "CREATE TABLE clienti (id int IDENTITY PRIMARY KEY, nome nvarchar(50), \
         telefono varchar(20), scaduto bit);\n\
         CREATE TABLE chiamate (cliente_id int, ora datetime2);\n\
         INSERT INTO clienti (nome, telefono, scaduto) VALUES (N'Rossi', '3990001122', 1);",
    );
    let code = r#"function main(vars) {
  const r = db.query("crm", "SELECT id, nome, scaduto FROM clienti WHERE telefono = @P1",
    [vars["caller.number"]], { max_rows: 1 });
  const c = r.rows[0];
  const w = db.execute("crm",
    "INSERT INTO chiamate (cliente_id, ora) VALUES (@P1, SYSUTCDATETIME())", [c.id]);
  return { vars: { r: JSON.stringify({ q: r, w: w, frozen: Object.isFrozen(r.rows[0]) }) } };
}"#;
    let audit = Arc::new(RecAudit::default());
    let run = prepare(
        &ms,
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
                { "name": "scaduto", "type": "bool" }
            ],
            "rows": [{ "id": 1, "nome": "Rossi", "scaduto": true }],
            "truncated": false
        })
    );
    assert_eq!(r["w"], json!({ "affected": 1 }));
    assert_eq!(r["frozen"], json!(true));
    assert_eq!(ms.admin(ms.db(), "SELECT count(*) FROM chiamate"), "1");
    let entries = audit.entries.lock().unwrap().clone();
    assert_eq!(entries.len(), 1);
    assert!(
        entries[0].1.starts_with(&format!(
            "prova db db crm mssql {TLS_NAME}:{}/{} execute INSERT sha ",
            ms.port(),
            ms.db()
        )),
        "{}",
        entries[0].1
    );
    assert_eq!(outcome.record.db[0].engine, "mssql");
}

#[tokio::test]
async fn mssql_unnamed_column_is_col1() {
    let ms = Ms::new();
    ms.setup("CREATE TABLE t (id int); INSERT INTO t VALUES (1), (2), (3);");
    let code = r#"import json

def main(vars):
    r = db.query("crm", "SELECT COUNT(*), MAX(id) AS massimo FROM t")
    try:
        db.query("crm", "SELECT id, id FROM t")
        dup = "no"
    except DbError as e:
        dup = e.code + ":" + e.message
    return {"vars": {"r": json.dumps({"columns": r.columns, "rows": r.rows, "dup": dup})}}
"#;
    let run = prepare(
        &ms,
        code,
        Opts {
            language: Language::Python,
            ..Opts::default()
        },
    )
    .await;
    let (r, _) = run.results().await;
    assert_eq!(
        r["columns"],
        json!([{ "name": "col1", "type": "int" }, { "name": "massimo", "type": "int" }])
    );
    assert_eq!(r["rows"], json!([{ "col1": 3, "massimo": 3 }]));
    assert!(
        r["dup"]
            .as_str()
            .unwrap()
            .starts_with("invalid_request:operazione sul database non riuscita: invalid_request"),
        "{r}"
    );
    assert!(r["dup"].as_str().unwrap().contains("usa un alias"), "{r}");
}

#[tokio::test]
async fn mssql_batch_rolls_back_at_index() {
    let ms = Ms::new();
    ms.setup("CREATE TABLE t (id int PRIMARY KEY)");
    let ops = r#"
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (@P1)", params: [1] },
        { sql: "INSERT INTO t VALUES (@P1)", params: [2] },
        { sql: "INSERT INTO t VALUES (@P1)", params: [1] },
      ]),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (@P1)", params: [5] },
        { sql: "UPDATE t SET id = 6 WHERE id = @P1", params: [5] },
      ]),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (@P1)", params: [7] },
        { sql: "INSERT INTO t VALUES (@P1)", params: [] },
      ]),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (@P1)", params: [8] },
        { sql: "EXEC sp_who", params: [] },
      ]),
    "#;
    let run = prepare(&ms, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(r[0]["err"], "database", "{r}");
    assert_eq!(r[0]["index"], 2);
    assert_eq!(r[0]["sqlstate"], "2627");
    assert_eq!(r[1]["ok"], json!({ "affected": [1, 1] }));
    // Segnaposto senza parametro: errore del server all'indice 1.
    assert_eq!(r[2]["err"], "database", "{r}");
    assert_eq!(r[2]["index"], 1);
    // `EXEC` rifiutato prima di aprire la transazione.
    assert_eq!(r[3]["err"], "invalid_request", "{r}");
    assert_eq!(r[3]["index"], 1);
    assert_eq!(ms.rows_of("t"), "6");
}

#[tokio::test]
async fn mssql_types_column_by_column() {
    let ms = Ms::new();
    let sql = "SELECT CAST(1 AS bit) AS b, CAST(7 AS tinyint) AS ti, CAST(-3 AS smallint) AS si, \
        CAST(42 AS int) AS i, CAST(9007199254740993 AS bigint) AS big, \
        CAST(1.1 AS real) AS r, CAST(2.5 AS float) AS f, \
        CAST(12.30 AS decimal(10,2)) AS d, CAST(-0.005 AS numeric(5,3)) AS n, \
        CAST(12.3 AS money) AS m, CAST(-4.5 AS smallmoney) AS sm, \
        CAST('A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11' AS uniqueidentifier) AS u, \
        CAST('2026-12-19' AS date) AS dt, CAST('10:20:30.125' AS time(3)) AS tm, \
        CAST('2026-12-19 10:20:30.1234567' AS datetime2) AS dt2, \
        CAST('2026-12-19 10:20:30' AS datetime) AS dtm, \
        CAST('2026-12-19 10:21' AS smalldatetime) AS sdt, \
        CAST('2026-12-19 10:00:00 +02:00' AS datetimeoffset) AS dto, \
        N'città' AS nv, CAST('abc' AS varchar(10)) AS v, CAST('ab ' AS char(3)) AS c, \
        CAST(0x0102FF AS varbinary(10)) AS vb, CAST('<a>1</a>' AS xml) AS x, \
        CAST(NULL AS int) AS nul";
    let ops = format!(
        r#"() => db.query("crm", "{sql}"),
      () => db.query("crm", "SELECT geography::Point(45, 9, 4326) AS g"),
      () => db.query("crm", "SELECT @P1 AS a, @P2 AS b, @P3 AS c, @P4 AS d, @P5 AS e",
                     [9007199254740991, 1.5, true, null, {{ k: [1] }}]),"#
    );
    let run = prepare(&ms, &js(&ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    let types: Vec<&str> = r[0]["ok"]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "bool",
            "int",
            "int",
            "int",
            "int",
            "float",
            "float",
            "decimal",
            "decimal",
            "decimal",
            "decimal",
            "uuid",
            "date",
            "time",
            "datetime",
            "datetime",
            "datetime",
            "datetime_tz",
            "text",
            "text",
            "text",
            "binary",
            "text",
            "int"
        ]
    );
    assert_eq!(
        r[0]["ok"]["rows"][0],
        json!({
            "b": true, "ti": 7, "si": -3, "i": 42, "big": "9007199254740993",
            "r": 1.1, "f": 2.5, "d": "12.30", "n": "-0.005", "m": "12.3000", "sm": "-4.5000",
            "u": "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11",
            "dt": "2026-12-19", "tm": "10:20:30.125000",
            "dt2": "2026-12-19T10:20:30.123456", "dtm": "2026-12-19T10:20:30",
            "sdt": "2026-12-19T10:21:00", "dto": "2026-12-19T08:00:00Z",
            "nv": "città", "v": "abc", "c": "ab ", "vb": "AQL/", "x": "<a>1</a>", "nul": null
        })
    );
    assert_eq!(r[1]["err"], "unsupported_type", "{r}");
    assert!(
        r[1]["message"].as_str().unwrap().contains("colonna g"),
        "{r}"
    );
    assert_eq!(
        r[2]["ok"]["rows"][0],
        json!({ "a": 9007199254740991_i64, "b": 1.5, "c": true, "d": null, "e": "{\"k\":[1]}" })
    );
}

// ---------------------------------------------------------- sola lettura ----

#[tokio::test]
async fn mssql_query_always_rolls_back() {
    // Review Focus 4: una `query` non scrive (le scritture si rifiutano;
    // che il `ROLLBACK` annulli ciò che passa lo prova
    // `mssql_transaction_changed_is_caught_downstream`); dopo un errore a
    // metà, un tempo scaduto e un'uscita anticipata nessuna transazione resta
    // aperta (la `query` seguente trova `@@TRANCOUNT` = 1, la sua).
    let ms = Ms::new();
    ms.setup(
        "CREATE TABLE t (id int);\n\
         CREATE TABLE grande (n int);\n\
         INSERT INTO grande SELECT TOP 5000 ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) \
         FROM sys.all_objects a CROSS JOIN sys.all_objects b;",
    );
    let level = r#"() => db.query("crm", "SELECT @@TRANCOUNT AS n")"#;
    let ops = format!(
        r#"
      () => db.query("crm", "SELECT 1COMMIT INSERT INTO t VALUES (9)"),
      () => db.query("crm", "INSERT INTO t VALUES (2)"),
      {level},
      () => db.query("crm", "SELECT 10 / (3 - n) AS x FROM grande WHERE n < 6 ORDER BY n"),
      {level},
      () => db.query("crm", "SELECT n FROM grande ORDER BY n", [], {{ max_rows: 2 }}),
      {level},
      () => db.query("crm", "SELECT 1 AS a; WAITFOR DELAY '00:00:10'",
                     [], {{ timeout_ms: 500 }}),
      {level},
    "#
    );
    let run = prepare(&ms, &js_spin(&ops, ALL, 4000), Opts::default()).await;
    let started = Instant::now();
    let go = tokio::spawn(async move {
        let out = run.results().await;
        drop(run);
        out
    });
    // Mentre lo script resta vivo con la connessione aperta: nessuna
    // transazione nelle sessioni del login.
    tokio::time::sleep(Duration::from_millis(3000)).await;
    assert!(started.elapsed() < Duration::from_millis(4500));
    assert!(ms.sessions() >= 1, "la connessione doveva essere aperta");
    assert_eq!(ms.open_transactions(), 0);
    let (r, _) = go.await.unwrap();
    assert_eq!(
        codes(&r),
        [
            "invalid_request",
            "invalid_request",
            "ok",
            "database",
            "ok",
            "ok",
            "ok",
            "timeout",
            "ok"
        ],
        "{r}"
    );
    assert_eq!(r[3]["sqlstate"], "8134");
    assert_eq!(r[5]["ok"]["rows"], json!([{ "n": 1 }, { "n": 2 }]));
    assert_eq!(r[5]["ok"]["truncated"], json!(true));
    for i in [2, 4, 6, 8] {
        assert_eq!(r[i]["ok"]["rows"], json!([{ "n": 1 }]), "{i}: {r}");
    }
    assert_eq!(ms.rows_of("t"), "");
}

/// Un errore ordinario in `query` (divisione per zero, conversione) lascia
/// la connessione aperta: con il tetto di 4 aperture
/// (`MAX_SCRIPT_DB_CONNECTS`), sei errori e poi una lettura riuscita
/// dicono che non c'è stata nessuna riapertura.
#[tokio::test]
async fn mssql_query_error_keeps_connection() {
    let ms = Ms::new();
    let ops = r#"
      () => db.query("crm", "SELECT 1/0 AS x"),
      () => db.query("crm", "SELECT 1/0 AS x"),
      () => db.query("crm", "SELECT CAST('abc' AS int) AS x"),
      () => db.query("crm", "SELECT 1/0 AS x"),
      () => db.query("crm", "SELECT 1/0 AS x"),
      () => db.query("crm", "SELECT 1/0 AS x"),
      () => db.query("crm", "SELECT @@SPID AS s, @@TRANCOUNT AS n"),
    "#;
    let run = prepare(&ms, &js_spin(ops, ALL, 2500), Opts::default()).await;
    let go = tokio::spawn(async move {
        let out = run.results().await;
        drop(run);
        out
    });
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(ms.sessions(), 1, "una sola sessione per tutta la corsa");
    assert_eq!(ms.open_transactions(), 0);
    let (r, _) = go.await.unwrap();
    assert_eq!(
        codes(&r),
        [
            "database", "database", "database", "database", "database", "database", "ok"
        ],
        "{r}"
    );
    assert_eq!(r[0]["sqlstate"], "8134");
    assert_eq!(r[2]["sqlstate"], "245");
    assert_eq!(r[6]["ok"]["rows"][0]["n"], json!(1));
}

#[tokio::test]
async fn mssql_query_second_result_set_is_invalid_request() {
    let ms = Ms::new();
    ms.setup("CREATE TABLE t (id int);");
    let ops = r#"
      () => db.query("crm", "SELECT 1 AS a; SELECT 2 AS b"),
      () => db.query("crm", "SELECT 1 AS a; INSERT INTO t VALUES (1); SELECT 2 AS b"),
      () => db.query("crm", "SELECT 3 AS c"),
    "#;
    let run = prepare(&ms, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(
        codes(&r),
        ["invalid_request", "invalid_request", "ok"],
        "{r}"
    );
    assert!(
        r[0]["message"]
            .as_str()
            .unwrap()
            .contains("più insiemi di risultati"),
        "{r}"
    );
    assert_eq!(r[2]["ok"]["rows"], json!([{ "c": 3 }]));
    assert_eq!(ms.rows_of("t"), "");
}

#[tokio::test]
async fn mssql_execute_sums_affected() {
    let ms = Ms::new();
    ms.setup("CREATE TABLE t (id int);");
    let ops = r#"
      () => db.execute("crm", "INSERT INTO t VALUES (@P1), (@P2); UPDATE t SET id = id + 10", [1, 2]),
      () => db.execute("crm", "DELETE FROM t WHERE id = @P1", [11]),
      () => db.execute("crm", "UPDATE t SET id = id WHERE id = 999"),
    "#;
    let run = prepare(&ms, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(r[0]["ok"], json!({ "affected": 4 }), "{r}");
    assert_eq!(r[1]["ok"], json!({ "affected": 1 }));
    assert_eq!(r[2]["ok"], json!({ "affected": 0 }));
    assert_eq!(ms.rows_of("t"), "12");
}

#[tokio::test]
async fn mssql_statement_closing_transaction_is_invalid_request() {
    let ms = Ms::new();
    ms.setup("CREATE TABLE t (id int);\nGO\nCREATE PROCEDURE p_x AS INSERT INTO t VALUES (99);");
    let ops = r#"
      () => db.query("crm", "SELECT 1 AS a; COMMIT"),
      () => db.query("crm", "--x\rSELECT 1\nEXEC sp_x"),
      () => db.query("crm", "--x\rINSERT INTO t VALUES (1)\nSELECT 1 AS a"),
      () => db.query("crm", "SELECT 1 AS a\nGO\nINSERT INTO t VALUES (2)"),
      () => db.query("crm", "/* a /* b */ c */ EXEC sp_x"),
      () => db.query("crm", "SELECT 1 AS a; ROLLBACK; INSERT INTO t VALUES (3)"),
      () => db.execute("crm", "BEGIN TRAN; INSERT INTO t VALUES (4)"),
      () => db.execute("crm", "INSERT INTO t VALUES (5) COMMIT"),
      () => db.execute("crm", "--x\rCOMMIT\nINSERT INTO t VALUES (6)"),
      () => db.execute("crm", "SET IMPLICIT_TRANSACTIONS ON"),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (7)", params: [] },
        { sql: "INSERT INTO t VALUES (8); COMMIT", params: [] },
      ]),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (9)", params: [] },
        { sql: "--x\rEXEC sp_x\nINSERT INTO t VALUES (10)", params: [] },
      ]),
      () => db.execute("crm", "EXEC p_x"),
    "#;
    let audit = Arc::new(RecAudit::default());
    let run = prepare(
        &ms,
        &js(ops, ALL),
        Opts {
            audit: audit.clone(),
            ..Opts::default()
        },
    )
    .await;
    let (r, _) = run.results().await;
    let mut expected = vec!["invalid_request"; 12];
    expected.push("ok");
    assert_eq!(codes(&r), expected, "{r}");
    assert_eq!(r[10]["index"], 1);
    assert_eq!(r[11]["index"], 1);

    // Parola vietata attaccata a un numero (il lexer chiude il numero e
    // comincia una parola nuova).
    let ops = r#"
      () => db.query("crm", "SELECT 0x1ROLLBACK DELETE FROM t"),
      () => db.query("crm", "SELECT 1KILL 52"),
      () => db.query("crm", "SELECT 1e1COMMIT"),
      () => db.query("crm", "SELECT $1COMMIT"),
      () => db.query("crm", "SELECT .5COMMIT"),
      () => db.execute("crm", "UPDATE t SET id = 1COMMIT INSERT INTO t VALUES (11)"),
      () => db.execute("crm", "INSERT INTO t VALUES (0x1ROLLBACK)"),
      () => db.execute("crm", "UPDATE t SET id = $1COMMIT"),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (12)", params: [] },
        { sql: "UPDATE t SET id = 1COMMIT INSERT INTO t VALUES (13)", params: [] },
      ]),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (1e1EXEC p_x)", params: [] },
      ]),
    "#;
    let run = prepare(
        &ms,
        &js(ops, ALL),
        Opts {
            audit: audit.clone(),
            ..Opts::default()
        },
    )
    .await;
    let (r, _) = run.results().await;
    assert_eq!(codes(&r), vec!["invalid_request"; 10], "{r}");
    assert_eq!(r[8]["index"], 1);
    assert_eq!(r[9]["index"], 0);
    // Rifiutati prima dell'audit: solo l'ultima scrittura è nell'audit.
    assert_eq!(audit.entries.lock().unwrap().len(), 1);
    assert_eq!(ms.rows_of("t"), "99");
}

/// Difesa a valle, con il controllo delle parole saltato (solo nei test):
/// una transazione chiusa, aperta o cambiata da un enunciato si vede.
#[tokio::test]
async fn mssql_transaction_changed_is_caught_downstream() {
    yggdrasil_server::scripts::db::bypass_mssql_keyword_check(true);
    let ms = Ms::new();
    ms.setup("CREATE TABLE t (id int);");
    // Ogni rifiuto chiude la connessione: quattro aperture in tutto
    // (`MAX_SCRIPT_DB_CONNECTS`).
    let ops = r#"
      () => db.query("crm", "SELECT 1 AS a; INSERT INTO t VALUES (9)"),
      () => db.query("crm", "SELECT 1 AS a; COMMIT"),
      () => db.execute("crm", "BEGIN TRAN; INSERT INTO t VALUES (1)"),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES (2)", params: [] },
        { sql: "SAVE TRAN s; INSERT INTO t VALUES (3); COMMIT", params: [] },
        { sql: "INSERT INTO t VALUES (4)", params: [] },
      ]),
      () => db.query("crm", "SELECT @@TRANCOUNT AS n"),
    "#;
    let run = prepare(&ms, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(
        codes(&r),
        [
            "ok",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "ok"
        ],
        "{r}"
    );
    assert_eq!(r[3]["index"], 1);
    assert_eq!(r[4]["ok"]["rows"], json!([{ "n": 1 }]));
    // La riga 9 della `query` e la riga 1 sono annullate; il `COMMIT` infilato nel `batch` conferma 2 e 3
    // prima che il controllo a valle lo veda (per questo le parole si
    // rifiutano prima), la 4 non parte.
    assert_eq!(ms.rows_of("t"), "2,3");
}

/// Il server legge `1COMMIT` come `1` più `COMMIT` (per questo il
/// controllo delle parole divide i numeri come il lexer): con il controllo
/// saltato la `query` chiude la sua transazione e l'`INSERT` seguente va in
/// autocommit. La difesa a valle se ne accorge (errore 266 o transazione
/// cambiata) e chiude la connessione, ma la riga è scritta.
#[tokio::test]
async fn mssql_glued_keyword_is_read_by_server() {
    yggdrasil_server::scripts::db::bypass_mssql_keyword_check(true);
    let ms = Ms::new();
    ms.setup("CREATE TABLE t (id int);");
    let ops = r#"
      () => db.query("crm", "SELECT 1COMMIT INSERT INTO t VALUES (9)"),
      () => db.query("crm", "SELECT @@TRANCOUNT AS n"),
    "#;
    let run = prepare(&ms, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(codes(&r), ["invalid_request", "ok"], "{r}");
    assert!(
        r[0]["message"]
            .as_str()
            .unwrap()
            .contains("transazione chiusa o cambiata"),
        "{r}"
    );
    assert_eq!(r[1]["ok"]["rows"], json!([{ "n": 1 }]));
    assert_eq!(ms.rows_of("t"), "9");
}

/// Python: scrittura con parametri ed errore del server con `sqlstate`.
#[tokio::test]
async fn mssql_python_write_and_error() {
    let ms = Ms::new();
    ms.setup("CREATE TABLE t (id int PRIMARY KEY, nome nvarchar(20));");
    let code = r#"import json

def main(vars):
    w = db.execute("crm", "INSERT INTO t (id, nome) VALUES (@P1, @P2)", [1, "Rossi"])
    b = db.batch("crm", [{"sql": "INSERT INTO t (id) VALUES (@P1)", "params": [2]},
                         {"sql": "UPDATE t SET nome = @P1 WHERE id = @P2", "params": ["Verdi", 2]}])
    try:
        db.execute("crm", "INSERT INTO t (id) VALUES (@P1)", [1])
        dup = "no"
    except DbError as e:
        dup = e.code + ":" + str(e.sqlstate)
    try:
        db.query("crm", "SELECT 1COMMIT")
        ro = "no"
    except DbError as e:
        ro = e.code
    r = db.query("crm", "SELECT id, nome FROM t ORDER BY id")
    return {"vars": {"r": json.dumps({"w": w.affected, "b": b.affected, "dup": dup,
                                      "ro": ro, "rows": r.rows})}}
"#;
    let run = prepare(
        &ms,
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
        json!({ "w": 1, "b": [1, 1], "dup": "database:2627", "ro": "invalid_request",
                "rows": [{ "id": 1, "nome": "Rossi" }, { "id": 2, "nome": "Verdi" }] })
    );
}

// ------------------------------------------------------- tempo e caduta ----

#[tokio::test]
async fn mssql_timeout_with_waitfor() {
    let ms = Ms::new();
    let ops = r#"
      () => db.query("crm", "SELECT 1 AS a; WAITFOR DELAY '00:00:10'", [], { timeout_ms: 800 }),
      () => db.execute("crm", "WAITFOR DELAY '00:00:10'", [], { timeout_ms: 800 }),
      () => db.query("crm", "SELECT 2 AS due"),
    "#;
    let started = Instant::now();
    let run = prepare(&ms, &js(ops, ALL), Opts::default()).await;
    let (r, outcome) = run.results().await;
    assert!(started.elapsed() < Duration::from_secs(6));
    assert_eq!(codes(&r), ["timeout", "timeout", "ok"], "{r}");
    assert_eq!(r[2]["ok"]["rows"], json!([{ "due": 2 }]));
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("timeout"));
    assert!(
        wait_for(|| ms.running("WAITFOR") == 0, Duration::from_secs(2)).await,
        "WAITFOR ancora in corso"
    );

    // Tempo oltre il passo: vale il passo e l'attention ferma il lotto.
    let ops = r#"() => db.execute("crm", "WAITFOR DELAY '00:00:30'", [], { timeout_ms: 30000 })"#;
    let run = prepare(
        &ms,
        &js(ops, ALL),
        Opts {
            step: Duration::from_secs(3),
            ..Opts::default()
        },
    )
    .await;
    let started = Instant::now();
    let _ = run.go().await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert!(
        wait_for(|| ms.running("WAITFOR") == 0, Duration::from_secs(2)).await,
        "WAITFOR ancora in corso dopo il passo"
    );

    // Corsa caduta a metà: connessioni chiuse.
    let code = r#"function main(vars) {
  db.query("crm", "SELECT 1 AS a; WAITFOR DELAY '00:00:30'", [], { timeout_ms: 30000 });
  return { vars: {} };
}"#;
    let run = prepare(&ms, code, Opts::default()).await;
    let dropped = tokio::time::timeout(Duration::from_millis(1500), run.go()).await;
    assert!(dropped.is_err(), "la corsa doveva essere ancora in corso");
    drop(run);
    assert!(
        wait_for(|| ms.sessions() == 0, Duration::from_secs(3)).await,
        "sessioni del login ancora aperte dopo la caduta"
    );
}

// -------------------------------------------------------------- segreti ----

#[tokio::test]
async fn mssql_echo_password_is_masked() {
    // §20.3: password e stringa mascherate ovunque nei testi; nei dati solo
    // una cella uguale per intero; l'utente solo nei testi.
    let logs = capture_logs();
    let password = "Pw@:/%x-eco-7b21";
    let ms = Ms::with_password(password);
    ms.setup(&format!(
        "CREATE TABLE eco (id int, testo nvarchar(100));\n\
         CREATE TABLE unico (v nvarchar(64) PRIMARY KEY);\n\
         INSERT INTO eco VALUES (1, N'{password}'), (2, N'{}'), (3, N'prima {password} dopo'), \
         (4, N'{}');",
        encode(password),
        ms.user
    ));
    let ops = r#"
      () => db.query("crm", "SELECT testo FROM eco ORDER BY id"),
      () => db.query("crm", "SELECT SUSER_SNAME() AS testo"),
      () => {
        const u = db.query("crm", "SELECT testo FROM eco WHERE id = 4").rows[0].testo;
        log.info("utente " + u);
        db.execute("crm", "INSERT INTO unico VALUES (@P1)", [u]);
        return db.execute("crm", "INSERT INTO unico VALUES (@P1)", [u]);
      },
      () => {
        const t = db.query("crm", "SELECT testo FROM eco WHERE id = 3").rows[0].testo;
        log.info("riga " + t);
        db.execute("crm", "INSERT INTO unico VALUES (@P1)", [t]);
        return db.execute("crm", "INSERT INTO unico VALUES (@P1)", [t]);
      },
    "#;
    let keep = "(x) => x.rows.map((r) => r.testo.length)";
    let run = prepare(&ms, &js(ops, keep), Opts::default()).await;
    let (r, outcome) = run.results().await;
    assert_eq!(r[0]["ok"], json!([3, 3, 27, ms.user.len()]), "{r}");
    // L'utente rimandato dal server arriva com'è nei dati.
    assert_eq!(r[1]["ok"], json!([ms.user.len()]));
    assert_eq!(codes(&r)[2..], ["database", "database"]);
    assert_eq!(r[2]["sqlstate"], "2627");
    let m1 = r[2]["message"].as_str().unwrap();
    assert!(m1.contains("(***)") && !m1.contains(&ms.user), "{m1}");
    let m2 = r[3]["message"].as_str().unwrap();
    assert!(m2.contains("prima *** dopo"), "{m2}");
    let text = serde_json::to_string(&outcome.record).unwrap();
    assert!(text.contains("utente ***"), "{text}");
    assert!(text.contains("riga prima *** dopo"), "{text}");
    let log = logs.text();
    for secret in [password, encode(password).as_str(), ms.user.as_str()] {
        assert!(!text.contains(secret), "{secret} nel registro: {text}");
        assert!(!log.contains(secret), "{secret} nel log");
    }
}

#[tokio::test]
async fn mssql_auth_failure_is_auth() {
    let logs = capture_logs();
    let ms = Ms::new();
    let wrong = format!(
        "mssql://{}:{}@{TLS_NAME}:{}/{}?encrypt=true",
        ms.user,
        "Password-Sbagliata-55",
        ms.port(),
        ms.db()
    );
    let ops = r#"
      () => db.query("crm", "SELECT 1 AS x"),
      () => db.execute("crm", "INSERT INTO t VALUES (1)"),
    "#;
    let run = prepare(
        &ms,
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
    for secret in [wrong.as_str(), "Password-Sbagliata-55", ms.user.as_str()] {
        assert!(!record.contains(secret), "{secret} nel registro");
        assert!(!log.contains(secret), "{secret} nel log");
    }
    assert!(!log.contains("Login failed"), "testo del driver nel log");

    // Stringa senza utente: `invalid_secret` prima di connettersi.
    let anonymous = format!("mssql://{TLS_NAME}:{}/{}", ms.port(), ms.db());
    let run = prepare(
        &ms,
        &js(r#"() => db.query("crm", "SELECT 1 AS x")"#, ALL),
        Opts {
            uri: Some(anonymous),
            ..Opts::default()
        },
    )
    .await;
    assert_eq!(codes(&run.results().await.0), ["invalid_secret"]);
}

// ------------------------------------------------------------------ TLS ----

/// La cifratura della connessione vista dal server.
const ENCRYPTED: &str = r#"() => db.query("crm",
  "SELECT encrypt_option AS e FROM sys.dm_exec_connections WHERE session_id = @@SPID")"#;

#[tokio::test]
async fn mssql_tls_name_is_the_real_host() {
    let ms = Ms::new();
    let keep = "(x) => x.rows[0].e";
    let cases: [(&'static str, &'static str, bool, &str); 7] = [
        // Verifica completa sul nome vero con la radice di prova.
        (TLS_NAME, "encrypt=true", true, "TRUE"),
        // Senza la radice di prova la catena non si verifica (radici del
        // sistema).
        (TLS_NAME, "encrypt=true", false, "tls"),
        // Stesso indirizzo, nome che non è nel certificato.
        (WRONG_NAME, "encrypt=true", true, "tls"),
        // Indirizzo letterale: il nome è l'IP, non nel certificato.
        ("127.0.0.1", "encrypt=true", true, "tls"),
        // `trust_server_certificate=true`: mai `trust_cert()`, la verifica
        // resta completa (più stretta della stringa).
        (
            WRONG_NAME,
            "encrypt=true&trust_server_certificate=true",
            true,
            "tls",
        ),
        (TLS_NAME, "trust_server_certificate=true", true, "TRUE"),
        // `encrypt=false` verso un interno ammesso: in chiaro.
        ("127.0.0.1", "encrypt=false", false, "FALSE"),
    ];
    for (host, options, test_root, expected) in cases {
        let run = prepare(
            &ms,
            &js(ENCRYPTED, keep),
            Opts {
                host,
                options,
                test_root,
                ..Opts::default()
            },
        )
        .await;
        let (r, _) = run.results().await;
        let got = match &r[0]["err"] {
            Value::String(code) => code.clone(),
            _ => r[0]["ok"].as_str().unwrap_or_default().to_string(),
        };
        assert_eq!(got, expected, "{host} {options}: {r}");
    }
}
