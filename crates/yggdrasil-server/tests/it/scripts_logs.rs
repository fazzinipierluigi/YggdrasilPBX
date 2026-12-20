//! Log delle corse degli script (spec degli script, §9.2, §19, §27): una
//! corsa con un segreto riconoscibile (eco compresa) e un numero di prova,
//! log catturato a `trace`. Né il segreto né il numero compaiono, nemmeno
//! nello stderr di `muspell`; la riga `info` di fine passo c'è.

use crate::config_v1::capture_logs;

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use futures::future::BoxFuture;
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use yggdrasil_heimdall::ports::{ScriptPort, ScriptRun, SecretPort};
use yggdrasil_heimdall::scripts::{Script, code_sha256};
use yggdrasil_server::flows::script_port::{ScriptSource, ServerScripts};
use yggdrasil_server::scripts::ScriptsShared;
use yggdrasil_server::scripts::exec::ExecApprovalSource;
use yggdrasil_server::scripts::limiter::ScriptLimiter;
use yggdrasil_server::scripts::sandbox::SandboxState;
use yggdrasil_server::webhooks::WebhooksShared;
use yggdrasil_server::webhooks::net::DestinationPolicy;
use yggdrasil_vault::{SecretKind, SecretValue};
use yggdrasil_wire::scripts::{
    ApprovalStatus, ArgRule, CredentialGrant, CredentialMode, ExecGrant, Language, NetworkGrant,
    Scheme,
};
use zeroize::Zeroizing;

const SECRET_MARK: &str = "SEGRETO-MARCATORE-5b81d0";
const NUMBER_MARK: &str = "3990001122";
const SECRET_ID: &str = "6760a1b2c3d4e5f607182930";

struct OneScript(Mutex<Option<Script>>);

impl ScriptSource for OneScript {
    fn find<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<Script>, ()>> {
        Box::pin(async move {
            Ok(self
                .0
                .lock()
                .unwrap()
                .clone()
                .filter(|s| s.id.to_hex() == id))
        })
    }
}

struct OneSecret;

impl SecretPort for OneSecret {
    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>> {
        Box::pin(async move {
            if id != SECRET_ID {
                return Err(());
            }
            Ok(SecretValue {
                kind: SecretKind::Token,
                username: None,
                value: Zeroizing::new(SECRET_MARK.to_string()),
            })
        })
    }
}

async fn echo(request: Request) -> String {
    let auth = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    format!("eco {auth} {}", request.uri())
}

fn script(code: &str, port: u16) -> Script {
    let now = DateTime::now();
    Script {
        id: ObjectId::new(),
        name: "registro".to_string(),
        description: String::new(),
        language: Language::Javascript,
        code: code.to_string(),
        code_sha256: code_sha256(code),
        revision: 1,
        network: vec![NetworkGrant {
            host: "svc.test".to_string(),
            scheme: Scheme::Http,
            port: Some(port),
        }],
        credentials: vec![CredentialGrant {
            name: "crm".to_string(),
            secret_id: SECRET_ID.to_string(),
            mode: CredentialMode::Bearer,
            hosts: vec!["svc.test".to_string()],
        }],
        exec: Vec::new(),
        databases: vec![],
        unchecked: false,
        created_at: now,
        updated_at: now,
        updated_by: "test".to_string(),
    }
}

fn webhooks() -> WebhooksShared {
    let shared = WebhooksShared::default();
    shared.set_policy(DestinationPolicy {
        allow_loopback: true,
        lookup: Some(Arc::new(|name: &str| {
            name.ends_with(".test")
                .then(|| vec![std::net::IpAddr::V4(Ipv4Addr::LOCALHOST)])
        })),
        ..DestinationPolicy::default()
    });
    shared
}

async fn shared_for(program: PathBuf, dir: &std::path::Path) -> ScriptsShared {
    std::fs::create_dir_all(dir.join("vault")).unwrap();
    std::fs::write(dir.join("vault/master.key"), b"k").unwrap();
    let sandbox = SandboxState::new(program, dir.join("vault/master.key"));
    assert!(sandbox.probe_now().await.available);
    ScriptsShared {
        sandbox,
        limiter: ScriptLimiter::default(),
        ..Default::default()
    }
}

fn port(shared: &ScriptsShared, script: &Script) -> ServerScripts {
    ServerScripts {
        tenant: "acme".to_string(),
        scripts: shared.clone(),
        source: Arc::new(OneScript(Mutex::new(Some(script.clone())))),
        secrets: Arc::new(OneSecret),
        webhooks: webhooks(),
        approvals: Arc::new(AllApproved),
        timezone: "Europe/Rome".to_string(),
        audit: Arc::new(crate::script_port::NoDbAudit),
    }
}

/// Ogni coppia approvata.
struct AllApproved;

impl ExecApprovalSource for AllApproved {
    fn status<'a>(
        &'a self,
        _tenant: &'a str,
        _script_id: &'a str,
        _exec_name: &'a str,
        _code_sha256: &'a str,
        _request_sha256: &'a str,
    ) -> BoxFuture<'a, Result<Option<ApprovalStatus>, ()>> {
        Box::pin(async { Ok(Some(ApprovalStatus::Approved)) })
    }
}

fn request(script: &Script, outputs: &[&str]) -> ScriptRun {
    ScriptRun {
        script_id: script.id.to_hex(),
        vars: BTreeMap::from([("caller.number".to_string(), NUMBER_MARK.to_string())]),
        outputs: outputs.iter().map(|o| (*o).to_string()).collect(),
        destinations: Vec::new(),
        origin: yggdrasil_heimdall::ports::ScriptOrigin::Actuator {
            name: "a1".to_string(),
            run_id: "6760a1b2c3d4e5f607182930".to_string(),
        },
    }
}

#[tokio::test]
async fn run_never_logs_secret_or_number() {
    let logs = capture_logs();
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let port_no = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, Router::new().fallback(echo)).await;
    });
    let dir = tempfile::tempdir().unwrap();

    // `muspell` vero: richiesta con la credenziale e il numero nella query,
    // eco del segreto, righe di log ed errore con il numero.
    let code = format!(
        r#"function main(vars) {{
  const n = vars["caller.number"];
  const r = http.request({{ url: "http://svc.test:{port_no}/crm/" + n + "?n=" + n, credential: "crm" }});
  log.info("numero " + n + " " + r.body);
  log.warn(r.body);
  if (n.length > 3) throw new Error("errore per " + n + " " + r.body);
}}"#
    );
    let real = script(&code, port_no);
    let shared = shared_for(
        PathBuf::from(std::env::var("YGGDRASIL_TEST_MUSPELL").expect("YGGDRASIL_TEST_MUSPELL")),
        dir.path(),
    )
    .await;
    let failure = port(&shared, &real)
        .run(request(&real, &[]), Duration::from_secs(10))
        .await
        .unwrap_err();
    assert_eq!(failure.record.http.len(), 1);
    assert_eq!(failure.record.http[0].status, Some(200));

    // Finto `muspell` che scrive il segreto su stderr (come un panico che
    // riportasse un testo ricevuto): nel log solo a `debug`, mascherato.
    let bin = tempfile::tempdir().unwrap();
    let program = bin.path().join("muspell");
    let probe_ready = {
        let json = serde_json::json!({
            "t": "ready", "landlock_abi": 6, "seccomp": true, "no_new_privs": true,
            "probe": [
                { "path": dir.path().join("vault/master.key").to_string_lossy(), "errno": 13 },
                { "path": "/etc/passwd", "errno": 13 }
            ]
        });
        frame(&json)
    };
    let ready = frame(&serde_json::json!({
        "t": "ready", "landlock_abi": 6, "seccomp": true, "no_new_privs": true
    }));
    let http = frame(&serde_json::json!({
        "t": "http", "id": 1, "method": "GET", "url": format!("http://svc.test:{port_no}/x"),
        "headers": [], "credential": "crm", "timeout_ms": 2000
    }));
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nulimit -c 0\n/usr/bin/head -c 4 >/dev/null\ncase \"$1\" in\nprobe) {probe_ready}; kill -s SYS $$ ;;\nrun) {ready}; {http}; /usr/bin/sleep 0.5; echo 'panico: {SECRET_MARK}' >&2; exit 101 ;;\nesac\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let fake_shared = shared_for(program, dir.path()).await;
    let fake = script("function main(vars) {}", port_no);
    let _ = port(&fake_shared, &fake)
        .run(request(&fake, &[]), Duration::from_secs(10))
        .await;

    let text = logs.text();
    assert!(!text.contains(SECRET_MARK), "segreto nel log");
    assert!(!text.contains(NUMBER_MARK), "numero nel log");
    let id = real.id.to_hex();
    assert!(
        text.lines().any(|line| line.contains("INFO")
            && line.contains("acme")
            && line.contains(&id)
            && line.contains("script")),
        "nessuna riga info di fine passo: {text}"
    );
    // Dello stderr di `muspell` solo la misura, mai il testo.
    assert!(
        text.lines().any(|line| line.contains("DEBUG")
            && line.contains("stderr di muspell non registrato")
            && line.contains("stderr_bytes=")),
        "misura dello stderr di muspell non nel log a debug"
    );
    assert!(!text.contains("panico:"), "testo dello stderr nel log");
}

/// Cornice come argomento di `printf` (ogni byte in ottale).
fn frame(msg: &serde_json::Value) -> String {
    let json = serde_json::to_vec(msg).unwrap();
    let mut bytes = u32::try_from(json.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&json);
    let escaped: String = bytes.iter().map(|b| format!("\\{b:03o}")).collect();
    format!("printf '{escaped}'")
}

const ARG_MARK: &str = "ARGOMENTO-MARCATORE-7e19c4";
const STDIN_MARK: &str = "INGRESSO-MARCATORE-2d6a80";
const OUT_MARK: &str = "USCITA-MARCATORE-93f5b1";

/// Una corsa con un programma approvato: marcatori negli argomenti, in
/// `stdin` e nell'uscita, log catturato a `trace`. Nessuno compare; la riga
/// `info` di fine passo conta gli `exec`.
#[tokio::test]
async fn exec_never_logs_args_stdin_or_output() {
    let logs = capture_logs();
    let dir = tempfile::tempdir().unwrap();
    let line = format!("read l; echo {OUT_MARK} \"$l\" >&2; echo {OUT_MARK}; : {ARG_MARK}");
    let code = format!(
        r#"function main(vars) {{
  const r = exec.run("eco", ["-c", {line:?}], {{ stdin: "{STDIN_MARK}\n" }});
  log.info("uscita " + r.stdout.length + " " + r.exit);
}}"#
    );
    let mut s = script(&code, 1);
    s.exec = vec![ExecGrant {
        name: "eco".to_string(),
        path: "/bin/sh".to_string(),
        args: vec![
            ArgRule::Literal("-c".to_string()),
            ArgRule::Literal(line.clone()),
        ],
        read_paths: Vec::new(),
        reason: "prova".to_string(),
    }];
    let shared = shared_for(
        PathBuf::from(std::env::var("YGGDRASIL_TEST_MUSPELL").expect("YGGDRASIL_TEST_MUSPELL")),
        dir.path(),
    )
    .await;
    let outcome = port(&shared, &s)
        .run(request(&s, &[]), Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(outcome.record.exec.len(), 1);
    assert_eq!(outcome.record.exec[0].exit, Some(0));
    assert_eq!(
        outcome.record.logs[0].text,
        format!("uscita {} 0", OUT_MARK.len() + 1)
    );
    let text = logs.text();
    for mark in [ARG_MARK, STDIN_MARK, OUT_MARK] {
        assert!(!text.contains(mark), "{mark} nel log");
    }
    let id = s.id.to_hex();
    assert!(
        text.lines()
            .any(|line| line.contains("INFO") && line.contains(&id) && line.contains("exec=1")),
        "nessuna riga info con il numero di exec: {text}"
    );
}
