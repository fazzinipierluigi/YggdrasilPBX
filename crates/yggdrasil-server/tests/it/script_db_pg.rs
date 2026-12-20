//! Database degli script su PostgreSQL, con `muspell` vero (Task 7 del
//! piano dei database): `DbMediator`, PostgreSQL e ramo `db` di `converse`.
//!
//! L'istanza viene dal pool `packaging/dev/db-pool.sh` (TLS con il
//! certificato di prova per `db.yggdrasil.test`); ogni test crea un ruolo
//! proprio (così `pg_stat_activity` si guarda per utente) e lo cancella alla
//! fine. Il nome `db.yggdrasil.test` lo risolve la politica dei test verso
//! `127.0.0.1`: nessuna risoluzione vera, nessuna connessione fuori dal
//! loopback. Senza docker i test falliscono.

use crate::config_v1::capture_logs;
use crate::script_port::{
    NoDbAudit, data_dir, fake_shared, muspell, printf_frame, probed, ready_frame, wait_for,
};

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::process::Command;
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
use yggdrasil_server::scripts::ScriptsShared;
use yggdrasil_server::scripts::db::audit::DbAuditSink;
use yggdrasil_server::scripts::db::{ScriptDbNetwork, own_mongo};
use yggdrasil_server::scripts::exec::ExecApprovalSource;
use yggdrasil_server::webhooks::WebhooksShared;
use yggdrasil_server::webhooks::net::DestinationPolicy;
use yggdrasil_telephony::security::Cidr;
use yggdrasil_testkit::db::{DbServer, TLS_NAME, TestEngine};
use yggdrasil_vault::{SecretKind, SecretValue};
use yggdrasil_wire::scripts::{ApprovalStatus, DatabaseGrant, Language, NetworkGrant, Scheme};
use zeroize::Zeroizing;

const GRANT: &str = "crm";
const SECRET_ID: &str = "6760a1b2c3d4e5f6071829a0";
const CONTAINER: &str = "yggdrasil-test-db-postgres";
const STEP: Duration = Duration::from_secs(10);

// -------------------------------------------------------------- database ----

/// `psql` come amministratore nel container del pool: l'uscita o l'errore.
fn run_psql(database: &str, sql: &str) -> Result<String, String> {
    let out = Command::new("docker")
        .args([
            "exec",
            CONTAINER,
            "sh",
            "-c",
            r#"psql -v ON_ERROR_STOP=1 -qtA -U postgres -d "$1" -c "$2""#,
            "sh",
            database,
            sql,
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

fn try_psql(database: &str, sql: &str) -> Option<String> {
    run_psql(database, sql).ok()
}

fn psql(database: &str, sql: &str) -> String {
    run_psql(database, sql).unwrap_or_else(|e| panic!("psql non riuscito: {sql}: {e}"))
}

/// Un database di prova con un ruolo proprio che può leggere e scrivere
/// nelle tabelle create da [`Pg::setup`].
struct Pg {
    server: DbServer,
    role: String,
    password: String,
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

impl Pg {
    fn new() -> Pg {
        Pg::with_password("Pw-semplice-91c4")
    }

    fn with_password(password: &str) -> Pg {
        let server = DbServer::get(TestEngine::Postgres);
        let role = format!("r{}", server.database());
        psql(
            "postgres",
            &format!("CREATE ROLE {role} LOGIN PASSWORD '{password}'"),
        );
        psql(
            server.database(),
            &format!("GRANT ALL ON SCHEMA public TO {role}"),
        );
        Pg {
            server,
            role,
            password: password.to_string(),
        }
    }

    fn db(&self) -> &str {
        self.server.database()
    }

    /// Esegue `sql` come amministratore e dà al ruolo ogni diritto sulle
    /// tabelle e sulle funzioni dello schema.
    fn setup(&self, sql: &str) {
        psql(self.db(), sql);
        psql(
            self.db(),
            &format!(
                "GRANT ALL ON ALL TABLES IN SCHEMA public TO {r}; \
                 GRANT ALL ON ALL SEQUENCES IN SCHEMA public TO {r}",
                r = self.role
            ),
        );
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    /// La stringa di connessione verso `host` con `sslmode`.
    fn uri(&self, host: &str, sslmode: &str) -> String {
        format!(
            "postgres://{}:{}@{host}:{}/{}?sslmode={sslmode}",
            self.role,
            encode(&self.password),
            self.port(),
            self.db()
        )
    }

    fn count(&self, table: &str) -> i64 {
        psql(self.db(), &format!("SELECT count(*) FROM {table}"))
            .parse()
            .unwrap()
    }

    /// Connessioni del ruolo di prova al server.
    fn sessions(&self) -> i64 {
        psql(
            "postgres",
            &format!(
                "SELECT count(*) FROM pg_stat_activity WHERE usename = '{}'",
                self.role
            ),
        )
        .parse()
        .unwrap()
    }
}

impl Drop for Pg {
    fn drop(&mut self) {
        // Errori ignorati: il pool sta su tmpfs e i nomi sono casuali.
        let _ = try_psql(
            "postgres",
            &format!("DROP DATABASE IF EXISTS \"{}\" WITH (FORCE)", self.db()),
        );
        let _ = try_psql("postgres", &format!("DROP ROLE IF EXISTS {}", self.role));
    }
}

// ------------------------------------------------------------- ambiente ----

/// Le stringhe di connessione del test, per id del segreto.
struct DbSecrets(HashMap<String, (SecretKind, String)>);

impl DbSecrets {
    fn one(uri: &str) -> Arc<DbSecrets> {
        Arc::new(DbSecrets(HashMap::from([(
            SECRET_ID.to_string(),
            (SecretKind::Database, uri.to_string()),
        )])))
    }
}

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

/// Audit di prova: registra i soggetti e, se c'è, chiama `probe` prima di
/// rispondere (per vedere lo stato del database al momento della voce); con
/// `fail` la voce non si scrive.
#[derive(Default)]
struct RecAudit {
    entries: Mutex<Vec<(String, String)>>,
    fail: bool,
    #[allow(clippy::type_complexity)]
    probe: Option<Box<dyn Fn() -> i64 + Send + Sync>>,
    seen: Mutex<Vec<i64>>,
}

impl DbAuditSink for RecAudit {
    fn record<'a>(
        &'a self,
        _tenant: &'a str,
        user: &'a str,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<(), ()>> {
        Box::pin(async move {
            if let Some(probe) = &self.probe {
                let n = tokio::task::block_in_place(probe);
                self.seen.lock().unwrap().push(n);
            }
            if self.fail {
                return Err(());
            }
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

/// Come la piattaforma vede il loopback del pool.
#[derive(Clone, Copy, PartialEq)]
enum Loopback {
    /// Politica dei test: loopback ammesso in chiaro, radice di prova.
    Allowed,
    /// Come [`Loopback::Allowed`] senza la radice di prova.
    NoTestRoot,
    /// Nessuna scorciatoia: solo la lista della piattaforma.
    PlatformList,
}

fn webhooks(loopback: Loopback, ca: Vec<u8>) -> WebhooksShared {
    let shared = WebhooksShared::default();
    shared.set_policy(DestinationPolicy {
        allow_loopback: loopback != Loopback::PlatformList,
        extra_root_pem: (loopback != Loopback::NoTestRoot).then(|| Arc::new(ca)),
        lookup: Some(Arc::new(|name: &str| {
            (name == TLS_NAME).then(|| vec![IpAddr::V4(Ipv4Addr::LOCALHOST)])
        })),
        ..DestinationPolicy::default()
    });
    shared
}

/// Stato degli script dopo la sonda, con il MongoDB del centralino risolto
/// su un indirizzo che non c'entra.
async fn shared_state(data: &tempfile::TempDir) -> ScriptsShared {
    let shared = probed(muspell(), data.path()).await;
    own_mongo::set(&shared, vec![("10.200.0.1".parse().unwrap(), 27017)]);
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
            scheme: Scheme::Postgres,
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

/// Una corsa pronta: stato, porta e script.
struct Run {
    _data: tempfile::TempDir,
    shared: ScriptsShared,
    port: ServerScripts,
    script: Script,
}

struct Opts {
    host: &'static str,
    sslmode: &'static str,
    loopback: Loopback,
    language: Language,
    audit: Arc<dyn DbAuditSink>,
    uri: Option<String>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            host: TLS_NAME,
            sslmode: "disable",
            loopback: Loopback::Allowed,
            language: Language::Javascript,
            audit: Arc::new(NoDbAudit),
            uri: None,
        }
    }
}

async fn prepare(pg: &Pg, code: &str, opts: Opts) -> Run {
    let data = data_dir();
    let shared = shared_state(&data).await;
    let s = script(code, opts.language, opts.host, pg.port());
    let uri = opts.uri.unwrap_or_else(|| pg.uri(opts.host, opts.sslmode));
    let port = ServerScripts {
        tenant: "acme".to_string(),
        scripts: shared.clone(),
        source: Arc::new(OneScript(s.clone())),
        secrets: DbSecrets::one(&uri),
        webhooks: webhooks(opts.loopback, pg.server.ca_pem()),
        approvals: Arc::new(NoApprovals),
        timezone: "Europe/Rome".to_string(),
        audit: opts.audit,
    };
    Run {
        _data: data,
        shared,
        port,
        script: s,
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
        self.port.run(request(&self.script), STEP).await
    }

    /// La corsa riuscita e il valore JSON della variabile `r`.
    async fn results(&self) -> (Value, ScriptOutcome) {
        let outcome = match self.go().await {
            Ok(outcome) => outcome,
            Err(failure) => panic!("corsa fallita: {failure:?} {:?}", failure.record.error),
        };
        let r = outcome.vars.get("r").cloned().unwrap_or_default();
        (serde_json::from_str(&r).unwrap(), outcome)
    }
}

/// Codice JavaScript che esegue le operazioni `ops` (funzioni senza
/// argomenti) e restituisce in `r` l'esito di ognuna: `{ok}` oppure
/// `{err, message, index, sqlstate}`. `keep` riduce il risultato.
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

/// `KEEP` che lascia il risultato com'è.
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

// ---------------------------------------------------------------- lettura ----

#[tokio::test]
async fn pg_read_and_write() {
    let pg = Pg::new();
    pg.setup(
        "CREATE TABLE clienti (id serial PRIMARY KEY, nome text, telefono text, scaduto bool); \
              CREATE TABLE chiamate (cliente_id int, ora timestamptz); \
              INSERT INTO clienti (nome, telefono, scaduto) VALUES ('Rossi', '3990001122', true)",
    );
    let code = r#"function main(vars) {
  const r = db.query("crm", "SELECT id, nome, scaduto FROM clienti WHERE telefono = $1",
    [vars["caller.number"]], { max_rows: 1 });
  const c = r.rows[0];
  const w = db.execute("crm", "INSERT INTO chiamate (cliente_id, ora) VALUES ($1, now())", [c.id]);
  return { vars: { r: JSON.stringify({ q: r, w: w, frozen: Object.isFrozen(r.rows[0]) }) } };
}"#;
    let run = prepare(&pg, code, Opts::default()).await;
    let (r, _) = run.results().await;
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
    assert_eq!(pg.count("chiamate"), 1);
}

#[tokio::test]
async fn pg_read_and_write_python() {
    let pg = Pg::new();
    pg.setup(
        "CREATE TABLE clienti (id serial PRIMARY KEY, nome text, telefono text); \
              CREATE TABLE chiamate (cliente_id int); \
              INSERT INTO clienti (nome, telefono) VALUES ('Bianchi', '3990001122')",
    );
    let code = r#"import json

def main(vars):
    r = db.query("crm", "SELECT id, nome FROM clienti WHERE telefono = $1",
                 [vars["caller.number"]], max_rows=1)
    c = r.rows[0]
    w = db.execute("crm", "INSERT INTO chiamate (cliente_id) VALUES ($1)", [c["id"]])
    try:
        db.query("crm", "SELECT * FROM tabella_che_non_esiste")
        bad = "no"
    except DbError as e:
        bad = e.code + ":" + str(e.sqlstate)
    return {"vars": {"r": json.dumps({"nome": c["nome"], "affected": w.affected,
                                      "truncated": r.truncated, "bad": bad})}}
"#;
    let run = prepare(
        &pg,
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
        json!({ "nome": "Bianchi", "affected": 1, "truncated": false, "bad": "database:42P01" })
    );
    assert_eq!(pg.count("chiamate"), 1);
}

#[tokio::test]
async fn pg_batch_rolls_back_on_third() {
    let pg = Pg::new();
    pg.setup("CREATE TABLE t (id int PRIMARY KEY)");
    let ops = r#"
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES ($1)", params: [1] },
        { sql: "INSERT INTO t VALUES ($1)", params: [2] },
        { sql: "INSERT INTO t VALUES ($1)", params: [1] },
      ]),
      () => db.batch("crm", [
        { sql: "INSERT INTO t VALUES ($1)", params: [5] },
        { sql: "UPDATE t SET id = 6 WHERE id = $1", params: [5] },
      ]),
    "#;
    let run = prepare(&pg, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(r[0]["err"], "database");
    assert_eq!(r[0]["index"], 2);
    assert_eq!(r[0]["sqlstate"], "23505");
    assert_eq!(r[1]["ok"], json!({ "affected": [1, 1] }));
    // Del primo `batch` nessuna riga; del secondo la riga aggiornata.
    assert_eq!(
        psql(pg.db(), "SELECT string_agg(id::text, ',') FROM t"),
        "6"
    );
}

#[tokio::test]
async fn pg_types_column_by_column() {
    let pg = Pg::new();
    pg.setup("CREATE TYPE umore AS ENUM ('felice', 'triste')");
    let sql = "SELECT true AS b, 9007199254740991::int8 AS safe, 9007199254740992::int8 AS big, \
               (-32768)::int2 AS small, 1.5::float8 AS f, 1.1::float4 AS f4, 'NaN'::float8 AS nan, \
               '-Infinity'::float8 AS ninf, 12.30::numeric(10,2) AS dec, '-0.0005'::numeric AS dec2, \
               'NaN'::numeric AS decnan, 12.3::money AS soldi, 'testo'::text AS t, 'x'::char(3) AS c, \
               'felice'::umore AS e, 'A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11'::uuid AS u, \
               '2026-12-19'::date AS d, '10:20:30.5'::time AS tm, \
               '2026-12-19 10:20:30'::timestamp AS ts, \
               '2026-12-19 10:20:30.25+01'::timestamptz AS tz, \
               '{\"a\": [1, \"x\"]}'::jsonb AS j, '\\xff0010'::bytea AS bin, \
               ARRAY[1, NULL, 3]::int4[] AS arr, ARRAY[['a','b'],['c','d']] AS arr2, \
               NULL::int4 AS nulla, 1 AS col";
    let ops = format!(
        "() => db.query(\"crm\", {})",
        serde_json::to_string(sql).unwrap()
    );
    let run = prepare(&pg, &js(&ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    let ok = &r[0]["ok"];
    let types: Vec<(String, String)> = ok["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_string(),
                c["type"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let expected_types = [
        ("b", "bool"),
        ("safe", "int"),
        ("big", "int"),
        ("small", "int"),
        ("f", "float"),
        ("f4", "float"),
        ("nan", "float"),
        ("ninf", "float"),
        ("dec", "decimal"),
        ("dec2", "decimal"),
        ("decnan", "decimal"),
        ("soldi", "decimal"),
        ("t", "text"),
        ("c", "text"),
        ("e", "text"),
        ("u", "uuid"),
        ("d", "date"),
        ("tm", "time"),
        ("ts", "datetime"),
        ("tz", "datetime_tz"),
        ("j", "json"),
        ("bin", "binary"),
        ("arr", "array"),
        ("arr2", "array"),
        ("nulla", "int"),
        ("col", "int"),
    ];
    let expected_types: Vec<(String, String)> = expected_types
        .iter()
        .map(|(n, t)| (n.to_string(), t.to_string()))
        .collect();
    assert_eq!(types, expected_types);
    assert_eq!(
        ok["rows"][0],
        json!({
            "b": true, "safe": 9_007_199_254_740_991_i64, "big": "9007199254740992",
            "small": -32768, "f": 1.5, "f4": 1.1, "nan": "NaN", "ninf": "-Infinity",
            "dec": "12.30", "dec2": "-0.0005", "decnan": "NaN", "soldi": "12.30",
            "t": "testo", "c": "x  ", "e": "felice",
            "u": "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11",
            "d": "2026-12-19", "tm": "10:20:30.500000", "ts": "2026-12-19T10:20:30",
            "tz": "2026-12-19T09:20:30.250000Z", "j": { "a": [1, "x"] }, "bin": "/wAQ",
            "arr": [1, null, 3], "arr2": [["a", "b"], ["c", "d"]], "nulla": null, "col": 1
        })
    );

    // Un tipo senza conversione → `unsupported_type` con il nome della
    // colonna; colonne omonime e senza nome.
    let ops = r#"
      () => db.query("crm", "SELECT '1 day'::interval AS durata"),
      () => db.query("crm", "SELECT 1 AS a, 2 AS a"),
      () => db.query("crm", "SELECT 1, 2"),
      () => db.query("crm", "SELECT 'infinity'::date AS d, '-infinity'::timestamp AS ts, 'infinity'::timestamptz AS tz, ARRAY['-infinity'::date] AS a"),
    "#;
    let run = prepare(&pg, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(r[0]["err"], "unsupported_type");
    assert!(r[0]["message"].as_str().unwrap().contains("durata"), "{r}");
    assert_eq!(r[1]["err"], "invalid_request");
    assert!(
        r[1]["message"]
            .as_str()
            .unwrap()
            .contains("colonne con lo stesso nome: usa un alias")
    );
    assert_eq!(r[2]["ok"]["rows"], json!([{ "col1": 1, "col2": 2 }]));
    // `±infinity` come testo, nella forma del server (come per i `float`).
    assert_eq!(
        r[3]["ok"]["rows"],
        json!([{ "d": "infinity", "ts": "-infinity", "tz": "infinity", "a": ["-infinity"] }])
    );
}

#[tokio::test]
async fn pg_params_converted_by_prepared_types() {
    let pg = Pg::new();
    pg.setup("CREATE TABLE p (d date, n numeric(12,3), j jsonb, ts timestamptz, u uuid, i int8)");
    let ops = r#"
      () => db.execute("crm", "INSERT INTO p VALUES ($1, $2, $3, $4, $5, $6)",
        ["2026-12-19", 12.5, { "a": [1, 2] }, "2026-12-19T10:00:00Z",
         "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11", "9007199254740993"]),
      () => db.query("crm", "SELECT d, n, j, ts, i FROM p WHERE d = $1 AND n = $2", ["2026-12-19", "12.500"]),
      () => db.execute("crm", "INSERT INTO p (d) VALUES ($1)", ["non una data"]),
      () => db.execute("crm", "INSERT INTO p (d, n) VALUES ($1, $2)", ["2026-12-19", true]),
    "#;
    let run = prepare(&pg, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(r[0]["ok"], json!({ "affected": 1 }));
    assert_eq!(
        r[1]["ok"]["rows"],
        json!([{ "d": "2026-12-19", "n": "12.500", "j": { "a": [1, 2] },
                 "ts": "2026-12-19T10:00:00Z", "i": "9007199254740993" }])
    );
    assert_eq!(r[2]["err"], "invalid_request");
    assert!(
        r[2]["message"].as_str().unwrap().contains("parametro 1"),
        "{r}"
    );
    assert_eq!(r[3]["err"], "invalid_request");
    assert!(
        r[3]["message"].as_str().unwrap().contains("parametro 2"),
        "{r}"
    );
    assert_eq!(pg.count("p"), 1);
}

#[tokio::test]
async fn pg_query_write_is_read_only() {
    let pg = Pg::new();
    pg.setup("CREATE TABLE t (id int); \
              CREATE FUNCTION scrivi() RETURNS int LANGUAGE sql AS 'INSERT INTO t VALUES (1) RETURNING id'");
    // `query` ammette solo le parole di lettura (come MySQL e SQL Server):
    // `INSERT`, `CALL`, `DO`, `NOTIFY` non arrivano al server. Una scrittura
    // nascosta in una lettura (funzione, CTE scrivibile, `EXPLAIN ANALYZE`)
    // la ferma la transazione `READ ONLY`; ciò che la sola lettura ammette
    // (`set_config`) si annulla con il `ROLLBACK`.
    let ops = r#"
      () => db.query("crm", "INSERT INTO t VALUES (1) RETURNING id"),
      () => db.query("crm", "SELECT scrivi()"),
      () => db.query("crm", "SELECT count(*) AS n FROM t"),
      () => db.query("crm", "SELECT 1; INSERT INTO t VALUES (2)"),
      () => db.query("crm", "WITH x AS (INSERT INTO t VALUES (3) RETURNING id) SELECT * FROM x"),
      () => db.query("crm", "EXPLAIN ANALYZE INSERT INTO t VALUES (4)"),
      () => db.query("crm", "EXPLAIN (ANALYZE) INSERT INTO t VALUES (5)"),
      () => db.query("crm", "CALL p()"),
      () => db.query("crm", "DO $$ BEGIN END $$"),
      () => db.query("crm", "NOTIFY c"),
      () => db.query("crm", "/* x */ SELECT set_config('application_name', 'segno', false) AS s"),
      () => db.query("crm", "SELECT current_setting('application_name') AS s"),
      () => db.query("crm", "1SELECT 1"),
    "#;
    let audit = Arc::new(RecAudit::default());
    let run = prepare(
        &pg,
        &js(ops, ALL),
        Opts {
            audit: audit.clone(),
            ..Opts::default()
        },
    )
    .await;
    let (r, _) = run.results().await;
    assert_eq!(
        codes(&r),
        [
            "invalid_request",
            "read_only",
            "ok",
            "invalid_request",
            "read_only",
            "read_only",
            "read_only",
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "ok",
            "ok",
            "invalid_request",
        ]
    );
    assert_eq!(r[2]["ok"]["rows"], json!([{ "n": 0 }]));
    assert_eq!(r[10]["ok"]["rows"], json!([{ "s": "segno" }]));
    assert_ne!(r[11]["ok"]["rows"], json!([{ "s": "segno" }]), "{r}");
    assert_eq!(pg.count("t"), 0);
    // Le letture non vanno nell'audit.
    assert!(audit.entries.lock().unwrap().is_empty());
}

#[tokio::test]
async fn pg_transaction_control_refused() {
    // Le transazioni interattive sono fuori dalla spec (§18.1): ogni
    // enunciato di controllo è rifiutato in `execute` e in `batch` prima di
    // arrivare al server, anche dopo commenti, parentesi e in minuscolo.
    let pg = Pg::new();
    pg.setup("CREATE TABLE t (id int); INSERT INTO t VALUES (1)");
    let refused = [
        "BEGIN",
        "begin",
        "START TRANSACTION",
        "COMMIT",
        "end",
        "ROLLBACK",
        "abort",
        "SAVEPOINT s",
        "release savepoint s",
        "PREPARE TRANSACTION 'x'",
        "COMMIT PREPARED 'x'",
        "ROLLBACK PREPARED 'x'",
        "SET TRANSACTION READ WRITE",
        "set session characteristics as transaction read write",
        "-- nota\nBEGIN",
        "/* a /* b */ c */ commit",
        "(BEGIN",
        "/*x*/set/*y*/transaction isolation level serializable",
    ];
    let mut ops = Vec::new();
    for sql in refused {
        let sql = serde_json::to_string(sql).unwrap();
        ops.push(format!("() => db.execute(\"crm\", {sql})"));
        ops.push(format!(
            "() => db.batch(\"crm\", [{{ sql: \"UPDATE t SET id = 2\", params: [] }}, {{ sql: {sql}, params: [] }}])"
        ));
    }
    // Un solo enunciato per chiamata: il protocollo esteso rifiuta il resto.
    ops.push(r#"() => db.execute("crm", "UPDATE t SET id = 3; COMMIT")"#.to_string());
    ops.push(r#"() => db.execute("crm", "UPDATE t SET id = id + 10")"#.to_string());
    // Al più 20 operazioni per corsa: più corse; esito compatto
    // (`codice:indice`) perché `r` stia sotto i 4 KiB.
    let audit = Arc::new(RecAudit::default());
    let mut got: Vec<String> = Vec::new();
    for chunk in ops.chunks(18) {
        let code = format!(
            r#"const OPS = [{}];
function main(vars) {{
  const out = OPS.map((op) => {{
    try {{ return "ok:" + JSON.stringify(op()); }}
    catch (e) {{
      if (e.code === undefined) throw e;
      return e.code + ":" + e.index + (e.message.includes("controllo delle transazioni") ? ":tx" : "");
    }}
  }});
  return {{ vars: {{ r: JSON.stringify(out) }} }};
}}"#,
            chunk.join(",\n")
        );
        let run = prepare(
            &pg,
            &code,
            Opts {
                audit: audit.clone(),
                ..Opts::default()
            },
        )
        .await;
        let (r, _) = run.results().await;
        got.extend(serde_json::from_value::<Vec<String>>(r).unwrap());
    }
    for (i, sql) in refused.iter().enumerate() {
        assert_eq!(got[2 * i], "invalid_request:null:tx", "{sql}");
        assert_eq!(got[2 * i + 1], "invalid_request:1:tx", "{sql}");
    }
    let n = refused.len() * 2;
    assert_eq!(got[n], "invalid_request:null", "{}", got[n]);
    assert_eq!(got[n + 1], r#"ok:{"affected":1}"#);
    // Nulla dei rifiutati è arrivato al server: niente audit, una sola
    // scrittura (l'ultima), fuori da ogni transazione.
    assert_eq!(audit.entries.lock().unwrap().len(), 1);
    assert_eq!(psql(pg.db(), "SELECT id FROM t"), "11");
}

#[tokio::test]
async fn pg_batch_transaction_pinned_when_keywords_slip() {
    // Difesa a valle: il controllo della prima parola è saltato (solo nei
    // test), quindi COMMIT, ROLLBACK e ROLLBACK TO arrivano al server a metà
    // `batch`. La transazione fissata (id e segno) se ne accorge: `ROLLBACK`,
    // connessione chiusa, errore per tutto il `batch`, nessun esito parziale.
    yggdrasil_server::scripts::db::bypass_transaction_keyword_check(true);
    let pg = Pg::new();
    pg.setup("CREATE TABLE t (id int)");
    let ops = r#"
      () => db.batch("crm", [{ sql: "INSERT INTO t VALUES (1)", params: [] },
                             { sql: "COMMIT", params: [] },
                             { sql: "INSERT INTO t VALUES (2)", params: [] }]),
      () => db.batch("crm", [{ sql: "INSERT INTO t VALUES (3)", params: [] },
                             { sql: "ROLLBACK", params: [] },
                             { sql: "INSERT INTO t VALUES (4)", params: [] }]),
      () => db.batch("crm", [{ sql: "INSERT INTO t VALUES (5)", params: [] },
                             { sql: "SAVEPOINT s", params: [] },
                             { sql: "INSERT INTO t VALUES (6)", params: [] },
                             { sql: "ROLLBACK TO SAVEPOINT s", params: [] },
                             { sql: "INSERT INTO t VALUES (7)", params: [] }]),
      () => db.batch("crm", [{ sql: "INSERT INTO t VALUES (8)", params: [] },
                             { sql: "SAVEPOINT s", params: [] },
                             { sql: "INSERT INTO t VALUES (9)", params: [] },
                             { sql: "RELEASE SAVEPOINT s", params: [] }]),
    "#;
    let run = prepare(&pg, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(
        codes(&r),
        [
            "invalid_request",
            "invalid_request",
            "invalid_request",
            "ok"
        ]
    );
    for result in &r.as_array().unwrap()[..3] {
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("transazione del batch chiusa o cambiata"),
            "{result}"
        );
        assert!(result["index"].is_null(), "{result}");
    }
    assert_eq!(r[3]["ok"], json!({ "affected": [1, 0, 1, 0] }));
    // Del primo resta solo quello che il COMMIT infilato ha già committato;
    // il resto del `batch` non è mai partito. Gli altri: nulla, poi 8 e 9.
    assert_eq!(
        psql(
            pg.db(),
            "SELECT string_agg(id::text, ',' ORDER BY id) FROM t"
        ),
        "1,8,9"
    );

    // `execute` che lascia un blocco aperto: controllo a valle, `ROLLBACK`,
    // connessione chiusa; la prossima operazione riapre.
    let ops = r#"
      () => db.execute("crm", "BEGIN"),
      () => db.execute("crm", "INSERT INTO t VALUES (10)"),
    "#;
    let run = prepare(&pg, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(codes(&r), ["invalid_request", "ok"]);
    assert!(
        r[0]["message"]
            .as_str()
            .unwrap()
            .contains("transazione lasciata aperta"),
        "{r}"
    );
    assert_eq!(pg.count("t"), 4);
}

#[tokio::test]
async fn db_record_sql_masked_with_first_grant_password() {
    // La prima operazione del permesso porta la password nel testo: il
    // registro la maschera (il permesso entra nella maschera durante
    // l'operazione, m1).
    let pg = Pg::new();
    let ops = format!("() => db.query(\"crm\", \"SELECT '{}' AS x\")", pg.password);
    let run = prepare(&pg, &js(&ops, ALL), Opts::default()).await;
    let (r, outcome) = run.results().await;
    assert_eq!(r[0]["ok"]["rows"], json!([{ "x": "***" }]));
    let sql = outcome.record.db[0].sql.as_deref().unwrap();
    assert_eq!(sql, "SELECT '***' AS x");
}

// ---------------------------------------------------------------- audit ----

#[tokio::test(flavor = "multi_thread")]
async fn db_write_audited_before_execution() {
    let pg = Pg::new();
    pg.setup("CREATE TABLE t (id int)");
    let db = pg.db().to_string();
    let audit = Arc::new(RecAudit {
        probe: Some(Box::new(move || {
            psql(&db, "SELECT count(*) FROM t").parse().unwrap()
        })),
        ..RecAudit::default()
    });
    let ops = r#"
      () => db.execute("crm", "INSERT INTO t VALUES ($1)", [1]),
      () => db.batch("crm", [{ sql: "insert into t values (2)", params: [] },
                             { sql: "UPDATE t SET id = 3 WHERE id = 2", params: [] }]),
    "#;
    let run = prepare(
        &pg,
        &js(ops, ALL),
        Opts {
            audit: audit.clone(),
            ..Opts::default()
        },
    )
    .await;
    let (r, _) = run.results().await;
    assert_eq!(codes(&r), ["ok", "ok"]);
    // Righe al momento di ogni voce: nessuna, poi quella del primo
    // `execute`. La voce precede sempre la scrittura.
    assert_eq!(*audit.seen.lock().unwrap(), [0, 1]);
    assert_eq!(pg.count("t"), 2);
    let entries = audit.entries.lock().unwrap().clone();
    let id = run.script.id.to_hex();
    assert_eq!(entries.len(), 2);
    for (user, _) in &entries {
        assert_eq!(*user, format!("script:{id}"));
    }
    let sha = yggdrasil_server::scripts::db::audit::fingerprint("INSERT INTO t VALUES ($1)");
    assert_eq!(
        entries[0].1,
        format!(
            "prova db db crm postgres {TLS_NAME}:{}/{} execute INSERT sha {sha} \
             da actuator benvenuto run 6760a1b2c3d4e5f607182930",
            pg.port(),
            pg.db()
        )
    );
    assert!(
        entries[1].1.contains(" batch INSERT+UPDATE sha "),
        "{}",
        entries[1].1
    );
    // Mai testo SQL, parametri, utente né password nell'audit.
    for (_, subject) in &entries {
        assert!(!subject.contains("VALUES"));
        assert!(!subject.contains(&pg.role));
        assert!(!subject.contains(&pg.password));
    }
}

#[tokio::test]
async fn db_audit_failure_blocks_write() {
    let pg = Pg::new();
    pg.setup("CREATE TABLE t (id int)");
    let audit = Arc::new(RecAudit {
        fail: true,
        ..RecAudit::default()
    });
    let ops = r#"
      () => db.execute("crm", "INSERT INTO t VALUES (1)"),
      () => db.batch("crm", [{ sql: "INSERT INTO t VALUES (2)", params: [] }]),
      () => db.query("crm", "SELECT count(*) AS n FROM t"),
    "#;
    let run = prepare(
        &pg,
        &js(ops, ALL),
        Opts {
            audit,
            ..Opts::default()
        },
    )
    .await;
    let (r, outcome) = run.results().await;
    assert_eq!(codes(&r), ["audit", "audit", "ok"]);
    assert_eq!(
        r[0]["message"],
        "operazione sul database non riuscita: audit"
    );
    assert_eq!(pg.count("t"), 0);
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("audit"));
}

// ---------------------------------------------------------------- limiti ----

#[tokio::test]
async fn db_rows_stop_at_limit_plus_one() {
    let pg = Pg::new();
    // Cento milioni di righe (funzione nella lista di selezione: il server
    // non le materializza): lette tutte, il contatore dei 4 MiB chiuderebbe
    // la connessione e il tempo non basterebbe.
    let ops = r#"
      () => db.query("crm", "SELECT generate_series(1, 100000000) AS g", [], { max_rows: 5 }),
      () => db.query("crm", "SELECT g FROM generate_series(1, 3) g", [], { max_rows: 3 }),
      () => db.query("crm", "SELECT g FROM generate_series(1, 500) g"),
    "#;
    let keep =
        "(x) => ({ n: x.rows.length, last: x.rows[x.rows.length - 1], truncated: x.truncated })";
    let started = Instant::now();
    let run = prepare(&pg, &js(ops, keep), Opts::default()).await;
    let (r, outcome) = run.results().await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(
        r[0]["ok"],
        json!({ "n": 5, "last": { "g": 5 }, "truncated": true })
    );
    assert_eq!(
        r[1]["ok"],
        json!({ "n": 3, "last": { "g": 3 }, "truncated": false })
    );
    assert_eq!(
        r[2]["ok"],
        json!({ "n": 100, "last": { "g": 100 }, "truncated": true })
    );
    assert_eq!(outcome.record.db[0].rows, Some(5));
    assert!(outcome.record.db[0].truncated);
}

#[tokio::test]
async fn db_wire_counter_cuts_at_4_mib() {
    let pg = Pg::new();
    let ops = r#"
      () => db.query("crm", "SELECT repeat('x', 5000000) AS t"),
      () => db.query("crm", "SELECT 1 AS uno"),
    "#;
    let run = prepare(&pg, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    // Oltre 4 MiB ricevuti: connessione chiusa (`network`); la prossima
    // operazione la riapre.
    assert_eq!(codes(&r), ["network", "ok"]);
    assert_eq!(r[1]["ok"]["rows"], json!([{ "uno": 1 }]));
}

#[tokio::test]
async fn pg_too_large_response() {
    let pg = Pg::new();
    let ops = r#"
      () => db.query("crm", "SELECT repeat('x', 300000) AS t"),
      () => db.query("crm", "SELECT g, repeat('y', 1000) AS t FROM generate_series(1, 400) g", [], { max_rows: 400 }),
      () => db.query("crm", "SELECT repeat('x', 200000) AS t"),
    "#;
    let keep = "(x) => x.rows.length";
    let run = prepare(&pg, &js(ops, keep), Opts::default()).await;
    let (r, outcome) = run.results().await;
    assert_eq!(codes(&r), ["too_large", "too_large", "ok"]);
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("too_large"));
    assert!(outcome.record.db[2].bytes > 200_000);
}

#[tokio::test]
async fn db_run_bytes_over_1_mib_is_too_large() {
    let pg = Pg::new();
    let one = r#"() => db.query("crm", "SELECT repeat('x', 250000) AS t")"#;
    let ops = [one; 5].join(",");
    let run = prepare(&pg, &js(&ops, "(x) => x.rows.length"), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(codes(&r), ["ok", "ok", "ok", "ok", "too_large"]);
}

#[tokio::test]
async fn db_sql_and_params_limits() {
    let pg = Pg::new();
    let ops = r#"
      () => db.query("crm", "SELECT 1 AS x /*" + "a".repeat(16 * 1024) + "*/"),
      () => db.query("crm", "SELECT 1 AS x", Array.from({ length: 101 }, (_, i) => i)),
      () => db.query("crm", "SELECT $1::text AS x", ["a".repeat(64 * 1024 + 1)]),
      () => db.batch("crm", Array.from({ length: 17 }, () => ({ sql: "SELECT 1", params: [] }))),
      () => db.query("crm", "SELECT length($1::text) AS n", ["a".repeat(60 * 1024)]),
    "#;
    let run = prepare(&pg, &js(ops, "(x) => x.rows"), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(codes(&r), ["limit", "limit", "limit", "limit", "ok"]);
    assert_eq!(r[4]["ok"], json!([{ "n": 61440 }]));
}

#[tokio::test]
async fn db_connects_over_4_is_limit() {
    let pg = Pg::new();
    // Ogni tempo scaduto chiude la connessione: la riapertura conta.
    let one = r#"() => db.query("crm", "SELECT pg_sleep(5)", [], { timeout_ms: 300 })"#;
    let ops = [one; 5].join(",");
    let run = prepare(&pg, &js(&ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(
        codes(&r),
        ["timeout", "timeout", "timeout", "timeout", "limit"]
    );
}

#[tokio::test]
async fn db_ops_over_20_is_limit_in_server() {
    // Un finto `muspell` che non conta: manda 21 operazioni di fila. Il
    // server risponde alle prime 20 (`not_granted`, nessun permesso) e
    // alla ventunesima `limit` senza guardare il permesso.
    let out_dir = tempfile::tempdir().unwrap();
    let out = out_dir.path().join("stdin.bin");
    let frames: String = (1..=21)
        .map(|id| {
            printf_frame(&json!({
                "t": "db", "id": id, "grant": "nessuno", "timeout_ms": 1000,
                "req": { "op": "query", "sql": "SELECT 1", "params": [] }
            }))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let result = printf_frame(&json!({ "t": "result", "vars": {}, "destination": null }));
    let body = format!(
        "exec 3<&0\n/usr/bin/cat > '{out}' <&3 2>/dev/null &\n{}\n{frames}\ni=0\nuntil /usr/bin/grep -qa '\"id\":21,' '{out}' || [ $i -ge 160 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done\n{result}",
        ready_frame(),
        out = out.display(),
    );
    let (_data, _bin, shared) = fake_shared(&body).await;
    let s = script(
        "function main(vars) {}",
        Language::Javascript,
        TLS_NAME,
        5432,
    );
    let port = ServerScripts {
        tenant: "acme".to_string(),
        scripts: shared.clone(),
        source: Arc::new(OneScript(Script {
            databases: Vec::new(),
            ..s.clone()
        })),
        secrets: DbSecrets::one("postgres://u@db.yggdrasil.test/x"),
        webhooks: WebhooksShared::default(),
        approvals: Arc::new(NoApprovals),
        timezone: "Europe/Rome".to_string(),
        audit: Arc::new(NoDbAudit),
    };
    let outcome = port.run(request(&s), STEP).await;
    let outcome = outcome.unwrap_or_else(|f| panic!("{f:?}"));
    let replies: Vec<Value> = split_frames(&std::fs::read(&out).unwrap())
        .into_iter()
        .filter(|f| f["t"] == "db_reply")
        .collect();
    assert_eq!(replies.len(), 21);
    for reply in &replies[..20] {
        assert_eq!(reply["err"]["code"], "not_granted", "{reply}");
    }
    assert_eq!(
        replies[20],
        json!({ "t": "db_reply", "id": 21, "err": { "code": "limit" } })
    );
    assert_eq!(outcome.record.db.len(), 20);
}

fn split_frames(mut bytes: &[u8]) -> Vec<Value> {
    let mut out = Vec::new();
    while bytes.len() >= 4 {
        let len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
        if bytes.len() < 4 + len {
            break;
        }
        out.push(serde_json::from_slice(&bytes[4..4 + len]).unwrap());
        bytes = &bytes[4 + len..];
    }
    out
}

// ------------------------------------------------------- tempo e caduta ----

#[tokio::test]
async fn pg_timeout_cancels_query() {
    let pg = Pg::new();
    let ops = r#"
      () => db.query("crm", "SELECT pg_sleep(10)", [], { timeout_ms: 1000 }),
      () => db.query("crm", "SELECT 2 AS due"),
    "#;
    let started = Instant::now();
    let run = prepare(&pg, &js(ops, ALL), Opts::default()).await;
    let (r, outcome) = run.results().await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(codes(&r), ["timeout", "ok"]);
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("timeout"));
    let active = || {
        psql(
            "postgres",
            &format!(
                "SELECT count(*) FROM pg_stat_activity WHERE usename = '{}' \
                 AND query LIKE '%pg_sleep%' AND state = 'active'",
                pg.role
            ),
        ) == "0"
    };
    assert!(
        wait_for(active, Duration::from_secs(1)).await,
        "pg_sleep ancora attiva"
    );
}

#[tokio::test]
async fn db_step_deadline_cancels_on_server() {
    // `timeout_ms` oltre il tempo del passo: scade prima il tempo del
    // mediatore (rimasto − 100 ms) e subito dopo il passo. L'annullamento
    // parte comunque sul server, per una lettura e per una scrittura.
    let pg = Pg::new();
    pg.setup("CREATE TABLE t (id int)");
    let read = r#"function main(vars) {
  db.query("crm", "SELECT pg_sleep(30)", [], { timeout_ms: 30000 });
  return { vars: {} };
}"#;
    let write = r#"function main(vars) {
  db.execute("crm", "INSERT INTO t SELECT 1 FROM pg_sleep(30)", [], { timeout_ms: 30000 });
  return { vars: {} };
}"#;
    for code in [read, write] {
        let run = prepare(&pg, code, Opts::default()).await;
        let started = Instant::now();
        let outcome = run
            .port
            .run(request(&run.script), Duration::from_secs(2))
            .await;
        assert!(outcome.is_err(), "la corsa doveva scadere");
        assert!(started.elapsed() < Duration::from_secs(4));
        let idle = || {
            psql(
                "postgres",
                &format!(
                    "SELECT count(*) FROM pg_stat_activity WHERE usename = '{}' \
                     AND query LIKE '%pg_sleep%' AND state = 'active'",
                    pg.role
                ),
            ) == "0"
        };
        assert!(
            wait_for(idle, Duration::from_secs(1)).await,
            "pg_sleep ancora attiva dopo lo scadere del passo"
        );
    }
    assert_eq!(pg.count("t"), 0);
}

#[tokio::test]
async fn db_connections_closed_on_mediator_drop() {
    let pg = Pg::new();
    let code = r#"function main(vars) {
  db.query("crm", "SELECT pg_sleep(30)", [], { timeout_ms: 30000 });
  return { vars: {} };
}"#;
    let run = prepare(&pg, code, Opts::default()).await;
    // La corsa cade a metà operazione (come per il riaggancio): il futuro
    // del passo si lascia cadere mentre `pg_sleep` gira.
    let dropped = tokio::time::timeout(Duration::from_millis(1500), run.go()).await;
    assert!(dropped.is_err(), "la corsa doveva essere ancora in corso");
    let gone = || pg.sessions() == 0;
    assert!(
        wait_for(gone, Duration::from_secs(1)).await,
        "connessioni del ruolo ancora aperte dopo la caduta"
    );
}

// -------------------------------------------------------------- segreti ----

#[tokio::test]
async fn db_echo_password_is_masked() {
    // §20.3: password e stringa mascherate ovunque nei testi; nei dati solo
    // una cella uguale per intero; l'utente solo nei testi, mai nei dati.
    let logs = capture_logs();
    let password = "Pw@:/%x-eco-7b21";
    let pg = Pg::with_password(password);
    pg.setup(&format!(
        "CREATE TABLE eco (testo text); \
         INSERT INTO eco VALUES ('{password}'), ('{}'), ('prima {password} dopo')",
        encode(password)
    ));
    // Le `vars` restituite passano per la maschera della rete: le prove
    // sui dati si fanno dentro lo script (lunghezze e confronti).
    let ops = r#"
      () => db.query("crm", "SELECT testo FROM eco"),
      () => db.query("crm", "SELECT current_user AS chi"),
      () => {
        const u = db.query("crm", "SELECT current_user AS chi").rows[0].chi;
        log.info("utente " + u);
        return db.query("crm", "SELECT $1::text::int AS n", [u]);
      },
      () => {
        const t = db.query("crm", "SELECT testo FROM eco").rows[2].testo;
        log.info("riga " + t);
        return db.query("crm", "SELECT $1::text::int AS n", [t]);
      },
    "#;
    let keep = "(x) => x.rows.map((r) => Object.values(r)[0].length)";
    let run = prepare(&pg, &js(ops, keep), Opts::default()).await;
    let (r, outcome) = run.results().await;
    // Uguale alla password (com'è e codificata) → `***`; la riga che la
    // contiene resta intera: 6 + 16 + 5 caratteri.
    assert_eq!(r[0]["ok"], json!([3, 3, 27]));
    // `current_user` arriva allo script com'è.
    assert_eq!(r[1]["ok"], json!([pg.role.len()]));
    // Nei messaggi d'errore utente e password sono mascherati.
    assert_eq!(codes(&r)[2..], ["database", "database"]);
    let m2 = r[2]["message"].as_str().unwrap();
    assert!(m2.contains("\"***\"") && !m2.contains(&pg.role), "{m2}");
    let m3 = r[3]["message"].as_str().unwrap();
    assert!(m3.contains("prima *** dopo"), "{m3}");
    // Registro (messaggi, `log` dello script) e log del server: né
    // password né utente.
    let text = serde_json::to_string(&outcome.record).unwrap();
    assert!(text.contains("utente ***"), "{text}");
    assert!(text.contains("riga prima *** dopo"), "{text}");
    let log = logs.text();
    for secret in [password, encode(password).as_str(), pg.role.as_str()] {
        assert!(!text.contains(secret), "{secret} nel registro: {text}");
        assert!(!log.contains(secret), "{secret} nel log");
    }
}

#[tokio::test]
async fn db_errors_carry_no_driver_text() {
    let logs = capture_logs();
    let pg = Pg::new();
    let wrong = format!(
        "postgres://{}:{}@{TLS_NAME}:{}/{}?sslmode=disable",
        pg.role,
        "Password-Sbagliata-55",
        pg.port(),
        pg.db()
    );
    let ops = r#"
      () => db.query("crm", "SELECT 1 AS x"),
      () => db.execute("crm", "INSERT INTO t VALUES (1)"),
    "#;
    let run = prepare(
        &pg,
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
    for secret in [wrong.as_str(), "Password-Sbagliata-55", pg.role.as_str()] {
        assert!(!record.contains(secret), "{secret} nel registro");
        assert!(!log.contains(secret), "{secret} nel log");
    }
    // Il registro ha il codice, il log il passo.
    assert_eq!(outcome.record.db[0].error.as_deref(), Some("auth"));
    assert!(log.contains("script: passo eseguito"));
}

// ------------------------------------------------------ rete e permessi ----

#[tokio::test]
async fn db_loopback_needs_platform_list() {
    let pg = Pg::new();
    let ops = r#"() => db.query("crm", "SELECT 1 AS x")"#;
    let opts = || Opts {
        loopback: Loopback::PlatformList,
        ..Opts::default()
    };
    let entry = |port: u16| ScriptDbNetwork {
        network: Cidr::parse("127.0.0.1/32").unwrap(),
        ports: vec![port],
        tenants: None,
    };
    let set = |shared: &ScriptsShared, list: Vec<ScriptDbNetwork>| {
        *shared.db_networks.write().unwrap() = Arc::new(list);
    };
    // Nessuna voce: `blocked`.
    let run = prepare(&pg, &js(ops, ALL), opts()).await;
    assert_eq!(codes(&run.results().await.0), ["blocked"]);
    // Voce con la porta giusta: riesce.
    let run = prepare(&pg, &js(ops, ALL), opts()).await;
    set(&run.shared, vec![entry(pg.port())]);
    assert_eq!(codes(&run.results().await.0), ["ok"]);
    // Voce con un'altra porta: `blocked`.
    let run = prepare(&pg, &js(ops, ALL), opts()).await;
    set(&run.shared, vec![entry(5432)]);
    assert_eq!(codes(&run.results().await.0), ["blocked"]);
}

#[tokio::test]
async fn db_not_granted_cases() {
    let pg = Pg::new();
    let ops = r#"
      () => db.query("sconosciuto", "SELECT 1"),
      () => db.find("crm", "clienti", {}),
      () => db.count("crm", "clienti", {}),
      () => db.query("crm", "SELECT 1 AS x"),
    "#;
    let run = prepare(&pg, &js(ops, ALL), Opts::default()).await;
    let (r, _) = run.results().await;
    assert_eq!(
        codes(&r),
        ["not_granted", "not_granted", "not_granted", "ok"]
    );

    // Host della stringa non coperto dal permesso.
    let other = format!(
        "postgres://{}:{}@altro.yggdrasil.test:{}/{}?sslmode=disable",
        pg.role,
        encode(&pg.password),
        pg.port(),
        pg.db()
    );
    let run = prepare(
        &pg,
        &js(r#"() => db.query("crm", "SELECT 1")"#, ALL),
        Opts {
            uri: Some(other),
            ..Opts::default()
        },
    )
    .await;
    assert_eq!(codes(&run.results().await.0), ["not_granted"]);

    // Stringa senza utente: mai l'utente del sistema né il predefinito del
    // driver, `invalid_secret` prima di connettersi.
    let anonymous = format!(
        "postgres://{TLS_NAME}:{}/{}?sslmode=disable",
        pg.port(),
        pg.db()
    );
    let run = prepare(
        &pg,
        &js(r#"() => db.query("crm", "SELECT 1")"#, ALL),
        Opts {
            uri: Some(anonymous),
            ..Opts::default()
        },
    )
    .await;
    assert_eq!(codes(&run.results().await.0), ["invalid_secret"]);
    assert_eq!(pg.sessions(), 0);
}

#[tokio::test]
async fn pg_record_and_log() {
    let logs = capture_logs();
    let pg = Pg::new();
    pg.setup("CREATE TABLE t (id int)");
    let ops = r#"
      () => db.execute("crm", "INSERT INTO t VALUES ($1), ($2)", [1, 2]),
      () => db.query("crm", "select id from t where id > $1", [0]),
      () => db.query("crm", "SELECT * FROM manca"),
    "#;
    let run = prepare(&pg, &js(ops, ALL), Opts::default()).await;
    let (r, outcome) = run.results().await;
    assert_eq!(codes(&r), ["ok", "ok", "database"]);
    let db = &outcome.record.db;
    assert_eq!(db.len(), 3);
    assert_eq!(db[0].grant, "crm");
    assert_eq!(db[0].engine, "postgres");
    assert_eq!(db[0].op, "execute");
    assert_eq!(db[0].verb, "INSERT");
    assert_eq!(db[0].params, 2);
    assert_eq!(db[0].affected, Some(2));
    assert_eq!(db[0].sha.len(), 12);
    assert_eq!(db[1].verb, "SELECT");
    assert_eq!(db[1].rows, Some(2));
    assert!(db[1].bytes > 0);
    assert!(db.iter().all(|op| op.duration_ms >= 0));
    // Testo e messaggio stanno nel registro (mascherati): il pannello e la
    // v1 li mostrano solo con `PersonalData: Lettura` (Task 11).
    assert_eq!(db[1].sql.as_deref(), Some("select id from t where id > $1"));
    assert_eq!(db[2].error.as_deref(), Some("database"));
    assert!(db[2].message.as_deref().unwrap().contains("manca"));
    // `Debug` senza testo né messaggio.
    let debug = format!("{:?}", db[2]);
    assert!(!debug.contains("manca"), "{debug}");
    // Log di fine passo con le operazioni e le scritture.
    let id = run.script.id.to_hex();
    let text = logs.text();
    let line = text
        .lines()
        .find(|l| l.contains("script: passo eseguito") && l.contains(&id))
        .unwrap_or_else(|| panic!("nessuna riga di fine passo: {text}"));
    assert!(line.contains("db=3"), "{line}");
    assert!(line.contains("db_writes=1"), "{line}");
    assert!(!text.contains("manca"), "testo SQL nel log");
}

// ------------------------------------------------------------------ TLS ----

/// La sessione è cifrata?
const SSL: &str =
    r#"() => db.query("crm", "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()")"#;

#[tokio::test]
async fn pg_tls_modes_against_pool() {
    let pg = Pg::new();
    let keep = "(x) => x.rows[0].ssl";
    let cases: [(&str, &str, Loopback, &str); 7] = [
        // Verifica completa sul nome del certificato con la radice di prova.
        (TLS_NAME, "verify-full", Loopback::Allowed, "ok"),
        // Senza la radice di prova la catena non si verifica.
        (TLS_NAME, "verify-full", Loopback::NoTestRoot, "tls"),
        // Indirizzo letterale: il nome non è nel certificato.
        ("127.0.0.1", "verify-full", Loopback::Allowed, "tls"),
        // `verify-ca`: catena sì, nome no (solo verso un interno o locale).
        ("127.0.0.1", "verify-ca", Loopback::Allowed, "ok"),
        ("127.0.0.1", "verify-ca", Loopback::NoTestRoot, "tls"),
        // `require`: cifrato, certificato non verificato.
        ("127.0.0.1", "require", Loopback::NoTestRoot, "ok"),
        // `disable`: in chiaro.
        ("127.0.0.1", "disable", Loopback::NoTestRoot, "ok"),
    ];
    for (host, mode, loopback, expected) in cases {
        let run = prepare(
            &pg,
            &js(SSL, keep),
            Opts {
                host,
                sslmode: mode,
                loopback,
                ..Opts::default()
            },
        )
        .await;
        let (r, _) = run.results().await;
        assert_eq!(codes(&r), [expected], "{host} {mode}: {r}");
        if expected == "ok" {
            assert_eq!(r[0]["ok"], json!(mode != "disable"), "{host} {mode}");
        }
    }
}
