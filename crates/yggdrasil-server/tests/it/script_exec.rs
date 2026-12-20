//! `exec` negli script (Fase 5, pezzo 4b, spec §16.4-§16.6, §19, piano
//! P4, P14-P18): `muspell` vero da `YGGDRASIL_TEST_MUSPELL`, approvazioni da
//! un finto `ExecApprovalSource` (mai un interruttore nel codice di
//! produzione), programmi di sistema (`/usr/bin/echo`, `/usr/bin/sleep`,
//! `/usr/bin/cat`, `/bin/sh`), che sono di root in cartelle di root.

use crate::config_v1::capture_logs;

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde_json::{Value, json};
use yggdrasil_heimdall::exec_rules::request_sha256;
use yggdrasil_heimdall::ports::{ScriptFailure, ScriptOutcome, ScriptPort, ScriptRun, SecretPort};
use yggdrasil_heimdall::scripts::{Script, code_sha256};
use yggdrasil_sandbox::proto::{ExecResponse, ServerMsg};
use yggdrasil_server::flows::script_port::{ScriptSource, ServerScripts};
use yggdrasil_server::scripts::ScriptsShared;
use yggdrasil_server::scripts::exec::{ExecApprovalSource, ExecCode, launch};
use yggdrasil_server::scripts::limiter::ScriptLimiter;
use yggdrasil_server::scripts::program::verify_program;
use yggdrasil_server::scripts::sandbox::SandboxState;
use yggdrasil_server::webhooks::WebhooksShared;
use yggdrasil_vault::SecretValue;
use yggdrasil_wire::scripts::{ApprovalStatus, ArgRule, ExecGrant, Language};

// ------------------------------------------------------------ ambiente ----

fn muspell() -> PathBuf {
    PathBuf::from(
        std::env::var("YGGDRASIL_TEST_MUSPELL")
            .expect("YGGDRASIL_TEST_MUSPELL mancante: lanciare con packaging/dev/test.sh"),
    )
}

fn data_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("vault")).unwrap();
    let key = dir.path().join("vault/master.key");
    std::fs::write(&key, b"chiave di prova").unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    dir
}

async fn probed_with(program: PathBuf, dir: &Path, limiter: ScriptLimiter) -> ScriptsShared {
    let sandbox = SandboxState::new(program, dir.join("vault/master.key"));
    let status = sandbox.probe_now().await;
    assert!(status.available, "sonda non riuscita: {status:?}");
    ScriptsShared {
        sandbox,
        limiter,
        ..Default::default()
    }
}

async fn probed(dir: &Path) -> ScriptsShared {
    probed_with(muspell(), dir, ScriptLimiter::default()).await
}

struct MemScripts(Script);

impl ScriptSource for MemScripts {
    fn find<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<Script>, ()>> {
        Box::pin(async move { Ok(Some(self.0.clone()).filter(|s| s.id.to_hex() == id)) })
    }
}

struct NoSecrets;

impl SecretPort for NoSecrets {
    fn resolve<'a>(&'a self, _id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>> {
        Box::pin(async { Err(()) })
    }
}

/// Approvazioni del test: lo stato per (nome, codice, richiesta), oppure
/// `default` per ogni coppia non elencata. Conta le letture.
#[derive(Default)]
struct FakeApprovals {
    map: Mutex<HashMap<(String, String, String), ApprovalStatus>>,
    default: Option<ApprovalStatus>,
    reads: AtomicUsize,
}

impl FakeApprovals {
    fn all(status: ApprovalStatus) -> Self {
        Self {
            default: Some(status),
            ..Self::default()
        }
    }

    fn set(&self, name: &str, code: &str, grant: &ExecGrant, status: ApprovalStatus) {
        self.map.lock().unwrap().insert(
            (name.to_string(), code_sha256(code), request_sha256(grant)),
            status,
        );
    }
}

impl ExecApprovalSource for FakeApprovals {
    fn status<'a>(
        &'a self,
        tenant: &'a str,
        _script_id: &'a str,
        exec_name: &'a str,
        code_sha256: &'a str,
        request_sha256: &'a str,
    ) -> BoxFuture<'a, Result<Option<ApprovalStatus>, ()>> {
        Box::pin(async move {
            assert_eq!(tenant, "acme");
            self.reads.fetch_add(1, Ordering::SeqCst);
            let key = (
                exec_name.to_string(),
                code_sha256.to_string(),
                request_sha256.to_string(),
            );
            Ok(self.map.lock().unwrap().get(&key).copied().or(self.default))
        })
    }
}

fn lit(text: &str) -> ArgRule {
    ArgRule::Literal(text.to_string())
}

fn pat(text: &str) -> ArgRule {
    ArgRule::Pattern(text.to_string())
}

fn grant(name: &str, path: &str, args: Vec<ArgRule>, read_paths: &[&str]) -> ExecGrant {
    ExecGrant {
        name: name.to_string(),
        path: path.to_string(),
        args,
        read_paths: read_paths.iter().map(|p| (*p).to_string()).collect(),
        reason: "prova".to_string(),
    }
}

fn eco() -> ExecGrant {
    grant(
        "eco",
        "/usr/bin/echo",
        vec![lit("--varco"), pat("[0-9]{1,3}")],
        &[],
    )
}

fn script(code: &str, exec: Vec<ExecGrant>) -> Script {
    let now = DateTime::now();
    Script {
        id: ObjectId::new(),
        name: "prova".to_string(),
        description: String::new(),
        language: Language::Javascript,
        code: code.to_string(),
        code_sha256: code_sha256(code),
        revision: 2,
        network: Vec::new(),
        credentials: Vec::new(),
        exec,
        databases: vec![],
        unchecked: false,
        created_at: now,
        updated_at: now,
        updated_by: "test".to_string(),
    }
}

/// Lo script fa le chiamate `calls` (`[nome, argomenti, opzioni?]`) e
/// restituisce in `r` il risultato o `{ code }` di ognuna.
fn calls_code(calls: &Value) -> String {
    format!(
        r#"const CALLS = {calls};
function main(vars) {{
  const out = [];
  for (const c of CALLS) {{
    const t0 = Date.now();
    try {{
      const r = c.length > 2 ? exec.run(c[0], c[1], c[2]) : exec.run(c[0], c[1]);
      out.push({{ exit: r.exit, signal: r.signal, stdout: r.stdout, stderr: r.stderr,
                 timed_out: r.timed_out, truncated: r.truncated, ms: Date.now() - t0 }});
    }} catch (e) {{
      out.push({{ code: e.code === undefined ? "eccezione" : e.code, ms: Date.now() - t0 }});
    }}
  }}
  return {{ vars: {{ r: JSON.stringify(out) }} }};
}}"#
    )
}

fn port(shared: &ScriptsShared, script: &Script, approvals: Arc<FakeApprovals>) -> ServerScripts {
    ServerScripts {
        tenant: "acme".to_string(),
        scripts: shared.clone(),
        source: Arc::new(MemScripts(script.clone())),
        secrets: Arc::new(NoSecrets),
        webhooks: WebhooksShared::default(),
        approvals,
        timezone: "Europe/Rome".to_string(),
        audit: Arc::new(crate::script_port::NoDbAudit),
    }
}

#[allow(clippy::result_large_err)]
async fn run(
    shared: &ScriptsShared,
    script: &Script,
    approvals: Arc<FakeApprovals>,
    timeout: Duration,
) -> Result<ScriptOutcome, ScriptFailure> {
    let request = ScriptRun {
        script_id: script.id.to_hex(),
        vars: Default::default(),
        outputs: vec!["r".to_string()],
        destinations: Vec::new(),
        origin: yggdrasil_heimdall::ports::ScriptOrigin::Actuator {
            name: "a1".to_string(),
            run_id: "6760a1b2c3d4e5f607182930".to_string(),
        },
    };
    port(shared, script, approvals).run(request, timeout).await
}

const STEP: Duration = Duration::from_secs(10);

fn results(outcome: &Result<ScriptOutcome, ScriptFailure>) -> Vec<Value> {
    match outcome {
        Ok(outcome) => serde_json::from_str(&outcome.vars["r"]).unwrap(),
        Err(failure) => panic!("corsa fallita: {failure:?} {:?}", failure.record.error),
    }
}

fn codes(outcome: &Result<ScriptOutcome, ScriptFailure>) -> Vec<String> {
    results(outcome)
        .iter()
        .map(|r| r["code"].as_str().unwrap_or("ok").to_string())
        .collect()
}

fn record_errors(outcome: &Result<ScriptOutcome, ScriptFailure>) -> Vec<Option<String>> {
    let record = match outcome {
        Ok(outcome) => &outcome.record,
        Err(failure) => &failure.record,
    };
    record.exec.iter().map(|e| e.error.clone()).collect()
}

/// Processi vivi con `needle` nella riga di comando.
fn processes_with(needle: &str) -> Vec<i32> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let Ok(cmdline) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let zombie = stat
            .rsplit_once(')')
            .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z'));
        if !zombie && String::from_utf8_lossy(&cmdline).contains(needle) {
            out.push(pid);
        }
    }
    out
}

// ------------------------------------------------------------- casi ----

#[tokio::test]
async fn approved_echo_runs() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    let s = script(
        &calls_code(&json!([["eco", ["--varco", "12"]]])),
        vec![eco()],
    );
    let approvals = Arc::new(FakeApprovals::default());
    approvals.set("eco", &s.code, &eco(), ApprovalStatus::Approved);
    let outcome = run(&shared, &s, approvals, STEP).await;
    let r = results(&outcome);
    assert_eq!(r[0]["stdout"], "--varco 12\n", "{r:?}");
    assert_eq!(r[0]["exit"], 0);
    assert_eq!(r[0]["stderr"], "");
    assert_eq!(r[0]["timed_out"], false);
    assert_eq!(r[0]["truncated"], false);
    let record = &outcome.as_ref().unwrap().record;
    assert_eq!(record.exec.len(), 1);
    let entry = &record.exec[0];
    assert_eq!(entry.name, "eco");
    assert_eq!(entry.exit, Some(0));
    assert_eq!(entry.signal, None);
    assert!(!entry.timed_out);
    assert_eq!(entry.stdout_bytes, 11);
    assert_eq!(entry.error, None);
    // Mai il testo dell'uscita né gli argomenti nel registro.
    let text = serde_json::to_string(record).unwrap();
    assert!(!text.contains("--varco"), "{text}");
}

#[tokio::test]
async fn statuses_map_to_codes() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    let names = ["p", "f", "v", "s", "w", "n"];
    let grants: Vec<ExecGrant> = names
        .iter()
        .map(|n| grant(n, "/usr/bin/echo", Vec::new(), &[]))
        .collect();
    let statuses = [
        ApprovalStatus::Pending,
        ApprovalStatus::Refused,
        ApprovalStatus::Revoked,
        ApprovalStatus::Superseded,
        ApprovalStatus::Withdrawn,
    ];
    // Al più 3 `exec` per corsa: tre corse dello stesso codice.
    let batches: [&[&str]; 3] = [&["p", "f", "v"], &["s", "w", "n"], &["assente"]];
    let expected: [&[&str]; 3] = [
        &["pending", "refused", "revoked"],
        &["not_granted", "not_granted", "not_granted"],
        &["not_granted"],
    ];
    let approvals = Arc::new(FakeApprovals::default());
    for (batch, expected) in batches.iter().zip(expected) {
        let calls: Vec<Value> = batch.iter().map(|n| json!([n, []])).collect();
        let s = script(&calls_code(&json!(calls)), grants.clone());
        // `n`: nessun record; `assente`: nome non nello script.
        for (g, status) in grants.iter().zip(statuses) {
            approvals.set(&g.name, &s.code, g, status);
        }
        let outcome = run(&shared, &s, approvals.clone(), STEP).await;
        assert_eq!(codes(&outcome), expected);
        // Ogni messaggio lascia una voce con il codice, nessun processo.
        assert_eq!(
            record_errors(&outcome),
            expected
                .iter()
                .map(|c| Some((*c).to_string()))
                .collect::<Vec<_>>()
        );
        for entry in &outcome.as_ref().unwrap().record.exec {
            assert_eq!(
                (entry.exit, entry.signal, entry.stdout_bytes),
                (None, None, 0)
            );
        }
    }
    // Il nome assente non legge nemmeno lo stato.
    assert_eq!(approvals.reads.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn args_outside_rules() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    let s = script(
        &calls_code(&json!([
            ["eco", ["--varco", "x"]],
            ["eco", ["--altro", "1"]],
            ["eco", ["--varco", "1", "2"]]
        ])),
        vec![eco()],
    );
    let outcome = run(
        &shared,
        &s,
        Arc::new(FakeApprovals::all(ApprovalStatus::Approved)),
        STEP,
    )
    .await;
    assert_eq!(codes(&outcome), ["args", "args", "args"]);
}

#[tokio::test]
async fn code_change_is_pending() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    let old = calls_code(&json!([["eco", ["--varco", "1"]]]));
    let new = format!("{old}\n// cambiato");
    let approvals = Arc::new(FakeApprovals::default());
    approvals.set("eco", &old, &eco(), ApprovalStatus::Approved);
    approvals.set("eco", &new, &eco(), ApprovalStatus::Pending);
    let s = script(&new, vec![eco()]);
    let outcome = run(&shared, &s, approvals, STEP).await;
    assert_eq!(codes(&outcome), ["pending"]);
}

#[tokio::test]
async fn return_to_approved_code_runs() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    let old = calls_code(&json!([["eco", ["--varco", "1"]]]));
    let new = format!("{old}\n// cambiato");
    let approvals = Arc::new(FakeApprovals::default());
    approvals.set("eco", &old, &eco(), ApprovalStatus::Approved);
    approvals.set("eco", &new, &eco(), ApprovalStatus::Pending);
    let changed = script(&new, vec![eco()]);
    assert_eq!(
        codes(&run(&shared, &changed, approvals.clone(), STEP).await),
        ["pending"]
    );
    let back = script(&old, vec![eco()]);
    let outcome = run(&shared, &back, approvals, STEP).await;
    assert_eq!(results(&outcome)[0]["stdout"], "--varco 1\n");
}

#[tokio::test]
async fn missing_program_is_exec_missing_with_warn() {
    let logs = capture_logs();
    let data = data_dir();
    let shared = probed(data.path()).await;
    let path = format!("/usr/local/bin/yggdrasil-test-assente-{}", ObjectId::new());
    let g = grant("manca", &path, Vec::new(), &[]);
    let s = script(&calls_code(&json!([["manca", []]])), vec![g]);
    let outcome = run(
        &shared,
        &s,
        Arc::new(FakeApprovals::all(ApprovalStatus::Approved)),
        STEP,
    )
    .await;
    assert_eq!(codes(&outcome), ["exec_missing"]);
    assert_eq!(record_errors(&outcome), [Some("exec_missing".to_string())]);
    let text = logs.text();
    assert!(
        text.lines().any(|line| line.contains("WARN")
            && line.contains("acme")
            && line.contains("manca")
            && line.contains("regular_file")),
        "nessun warn con il nome del controllo: {text}"
    );
}

#[tokio::test]
async fn cat_outside_read_paths_denied() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    let closed = grant("chiuso", "/usr/bin/cat", vec![lit("/etc/shells")], &[]);
    let open = grant(
        "aperto",
        "/usr/bin/cat",
        vec![lit("/etc/shells")],
        &["/etc/shells"],
    );
    let s = script(
        &calls_code(&json!([
            ["chiuso", ["/etc/shells"]],
            ["aperto", ["/etc/shells"]]
        ])),
        vec![closed, open],
    );
    let outcome = run(
        &shared,
        &s,
        Arc::new(FakeApprovals::all(ApprovalStatus::Approved)),
        STEP,
    )
    .await;
    let r = results(&outcome);
    assert_eq!(r[0]["stdout"], "", "{r:?}");
    assert!(
        r[0]["stderr"]
            .as_str()
            .unwrap()
            .contains("Permission denied"),
        "{r:?}"
    );
    assert_ne!(r[0]["exit"], 0);
    assert_eq!(
        r[1]["stdout"].as_str().unwrap(),
        std::fs::read_to_string("/etc/shells").unwrap()
    );
    assert_eq!(r[1]["exit"], 0);
}

#[tokio::test]
async fn exec_cannot_signal_or_steal_from_server() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    let pid = std::process::id();
    // Un bersaglio vivo dello stesso utente, capo del proprio gruppo: senza
    // seccomp `kill -0` riuscirebbe su pid e gruppo.
    let mut target = std::process::Command::new("/usr/bin/sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let other = target.id();
    // SAFETY: `kill` con segnale 0 verso il processo appena avviato dal test.
    assert_eq!(unsafe { libc::kill(other as i32, 0) }, 0);
    // SAFETY: come sopra, verso il suo gruppo.
    assert_eq!(unsafe { libc::kill(-(other as i32), 0) }, 0);
    let line = format!(
        "kill -0 {pid}; echo $?; kill -0 {other}; echo $?; kill -0 -{other}; echo $?; kill -0 -1; echo $?; kill -0 $$; echo $?"
    );
    let g = grant("segnale", "/bin/sh", vec![lit("-c"), lit(&line)], &[]);
    let s = script(&calls_code(&json!([["segnale", ["-c", line]]])), vec![g]);
    let outcome = run(
        &shared,
        &s,
        Arc::new(FakeApprovals::all(ApprovalStatus::Approved)),
        STEP,
    )
    .await;
    let _ = target.kill();
    let _ = target.wait();
    let r = results(&outcome);
    let statuses: Vec<&str> = r[0]["stdout"].as_str().unwrap().lines().collect();
    // Negati server, processo altrui, gruppo altrui e tutti; ammesso sé stesso.
    assert_eq!(statuses, ["1", "1", "1", "1", "0"], "{r:?}");
    assert!(
        r[0]["stderr"]
            .as_str()
            .unwrap()
            .contains("Operation not permitted"),
        "{r:?}"
    );
}

/// Un discendente staccato (pipe chiuse, capo uscito) muore con l'`exec`:
/// il gruppo si uccide prima di raccogliere il capo.
#[tokio::test]
async fn detached_child_dies_with_the_exec() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    let mark = "STACCATO-MARCATORE-4f2c19";
    // Solo comandi interni: Landlock `exec` non lascia lanciare altri file.
    let line = format!("( while :; do :; done ) >/dev/null 2>&1 </dev/null & echo ok; : {mark}");
    let g = grant("stacca", "/bin/sh", vec![lit("-c"), lit(&line)], &[]);
    let s = script(&calls_code(&json!([["stacca", ["-c", line]]])), vec![g]);
    let outcome = run(
        &shared,
        &s,
        Arc::new(FakeApprovals::all(ApprovalStatus::Approved)),
        STEP,
    )
    .await;
    let r = results(&outcome);
    assert_eq!(r[0]["stdout"], "ok\n", "{r:?}");
    assert_eq!(r[0]["timed_out"], false, "{r:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(processes_with(mark), Vec::<i32>::new());
}

#[tokio::test]
async fn sleep_times_out() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    // Un argomento riconoscibile fra i processi della macchina.
    let mark = "31.4159";
    let g = grant("dormi", "/usr/bin/sleep", vec![pat("[0-9.]+")], &[]);
    let s = script(&calls_code(&json!([["dormi", [mark]]])), vec![g]);
    let started = Instant::now();
    let outcome = run(
        &shared,
        &s,
        Arc::new(FakeApprovals::all(ApprovalStatus::Approved)),
        Duration::from_secs(3),
    )
    .await;
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_millis(3500), "{elapsed:?}");
    let r = results(&outcome);
    assert_eq!(r[0]["timed_out"], true, "{r:?}");
    let record = &outcome.as_ref().unwrap().record;
    assert!(record.exec[0].timed_out);
    assert_eq!(record.exec[0].error, None);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(processes_with(mark), Vec::<i32>::new());
}

/// Uscita enorme e strana: 1 MiB di `\x01` (JSON ×6), 10 MiB, byte non
/// UTF-8; su stderr 32 KiB di `\xff` (ognuno diventa U+FFFD, 3 byte).
#[tokio::test]
async fn stdout_flood_truncated_without_blocking() {
    let line = r#"d(){ i=0;while [ $i -lt $1 ];do v=$v$v;i=$((i+1));done;};v=$(printf '\1');d 20;printf %s "$v";v=a;d 20;for i in 1 2 3 4 5 6 7 8 9 0;do printf %s "$v";done;printf '\377\376';v=$(printf '\377');d 15;printf %s "$v">&2"#;
    assert!(line.chars().count() <= 256);
    let g = grant("piena", "/bin/sh", vec![lit("-c"), lit(line)], &[]);
    let plan = verify_program(&g).await.unwrap();
    let started = Instant::now();
    let response: ExecResponse = launch(
        &muspell(),
        plan,
        vec!["-c".to_string(), line.to_string()],
        String::new(),
        "Europe/Rome",
        started + Duration::from_secs(10),
    )
    .await
    .unwrap();
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
    assert!(response.truncated);
    assert!(!response.timed_out);
    assert_eq!(response.exit, Some(0));
    assert_eq!(response.stdout.len(), 64 * 1024);
    assert!(response.stdout.bytes().all(|b| b == 1));
    assert!(response.stderr.len() <= 16 * 1024);
    assert!(response.stderr.len() > 16 * 1024 - 4);
    assert!(response.stderr.chars().all(|c| c == '\u{fffd}'));
    let frame = serde_json::to_vec(&ServerMsg::ExecReply {
        id: 1,
        ok: Some(response),
        err: None,
    })
    .unwrap();
    assert!(frame.len() < 1024 * 1024, "{}", frame.len());
}

#[tokio::test]
async fn fourth_exec_is_limit() {
    let data = data_dir();
    let shared = probed(data.path()).await;
    let call = json!(["eco", ["--varco", "1"]]);
    let s = script(&calls_code(&json!([call, call, call, call])), vec![eco()]);
    let outcome = run(
        &shared,
        &s,
        Arc::new(FakeApprovals::all(ApprovalStatus::Approved)),
        STEP,
    )
    .await;
    assert_eq!(codes(&outcome), ["ok", "ok", "ok", "limit"]);
    assert_eq!(outcome.as_ref().unwrap().record.exec.len(), 3);
}

/// Il finto `muspell`: la prima sonda riesce, dopo `flip` fallisce; nel
/// modo `run` attende `go`, manda un `exec` e attende la risposta; nel
/// modo `exec` lascia un segno in `mark`.
fn fake_muspell(bin: &Path, data: &Path) -> PathBuf {
    let frame = |msg: &Value| {
        let json = serde_json::to_vec(msg).unwrap();
        let mut bytes = u32::try_from(json.len()).unwrap().to_be_bytes().to_vec();
        bytes.extend_from_slice(&json);
        let escaped: String = bytes.iter().map(|b| format!("\\{b:03o}")).collect();
        format!("printf '{escaped}'")
    };
    let probe = frame(&json!({
        "t": "ready", "landlock_abi": 6, "seccomp": true, "no_new_privs": true,
        "probe": [
            { "path": data.join("vault/master.key").to_string_lossy(), "errno": 13 },
            { "path": "/etc/passwd", "errno": 13 }
        ]
    }));
    let ready =
        frame(&json!({ "t": "ready", "landlock_abi": 6, "seccomp": true, "no_new_privs": true }));
    let exec = frame(&json!({ "t": "exec", "id": 1, "grant": "eco", "args": ["--varco", "1"] }));
    let result = frame(&json!({ "t": "result", "vars": {}, "destination": null }));
    let b = bin.display();
    // Lo stdin passa dal descrittore 3: dash dà /dev/null ai comandi in
    // background anche con `<&0`, e `cat` non vedeva nulla.
    let text = format!(
        "#!/bin/sh\nulimit -c 0\ncase \"$1\" in\n\
probe)\nif [ -e '{b}/flip' ]; then exit 1; fi\n/usr/bin/head -c 4 >/dev/null\n{probe}\nkill -s SYS $$\n;;\n\
run)\nexec 3<&0\n/usr/bin/cat > '{b}/out' <&3 2>/dev/null &\n{ready}\n: > '{b}/started'\n\
i=0\nuntil [ -e '{b}/go' ] || [ $i -ge 200 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done\n{exec}\n\
i=0\nuntil /usr/bin/grep -qa exec_reply '{b}/out' || [ $i -ge 160 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done\n{result}\n;;\n\
exec)\necho exec >> '{b}/mark'\nexit 1\n;;\nesac\n"
    );
    let path = bin.join("muspell");
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

async fn wait_for(path: &Path) {
    let started = Instant::now();
    while !path.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{path:?} mai creato"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn unavailable_sandbox_is_sandbox() {
    let data = data_dir();
    let bin = tempfile::tempdir().unwrap();
    let program = fake_muspell(bin.path(), data.path());
    let shared = probed_with(program, data.path(), ScriptLimiter::default()).await;
    let s = script("function main(vars) {}", vec![eco()]);
    let task = {
        let shared = shared.clone();
        let s = s.clone();
        tokio::spawn(async move {
            run(
                &shared,
                &s,
                Arc::new(FakeApprovals::all(ApprovalStatus::Approved)),
                STEP,
            )
            .await
        })
    };
    wait_for(&bin.path().join("started")).await;
    // La sonda ora fallisce: l'isolamento non è più confermato.
    std::fs::write(bin.path().join("flip"), b"").unwrap();
    assert!(!shared.sandbox.probe_now().await.available);
    std::fs::write(bin.path().join("go"), b"").unwrap();
    let outcome = task.await.unwrap();
    assert_eq!(record_errors(&outcome), [Some("sandbox".to_string())]);
    let out = std::fs::read(bin.path().join("out")).unwrap();
    assert!(
        String::from_utf8_lossy(&out)
            .contains(r#"{"t":"exec_reply","id":1,"err":{"code":"sandbox"}}"#)
    );
    assert!(!bin.path().join("mark").exists(), "lanciatore avviato");
}

#[tokio::test]
async fn limiter_full_is_limit_after_1s() {
    let data = data_dir();
    // Un solo posto per tenant: lo tiene `muspell run`.
    let shared = probed_with(muspell(), data.path(), ScriptLimiter::new(32, 1)).await;
    let s = script(
        &calls_code(&json!([["eco", ["--varco", "1"]]])),
        vec![eco()],
    );
    let outcome = run(
        &shared,
        &s,
        Arc::new(FakeApprovals::all(ApprovalStatus::Approved)),
        Duration::from_secs(5),
    )
    .await;
    let r = results(&outcome);
    assert_eq!(r[0]["code"], "limit", "{r:?}");
    let ms = r[0]["ms"].as_u64().unwrap();
    assert!((950..1600).contains(&ms), "{ms}");
}

#[test]
fn exec_codes_are_the_documented_ones() {
    let all = [
        ExecCode::NotGranted,
        ExecCode::Pending,
        ExecCode::Refused,
        ExecCode::Revoked,
        ExecCode::Args,
        ExecCode::ExecMissing,
        ExecCode::Limit,
        ExecCode::Timeout,
        ExecCode::Sandbox,
    ];
    let names: Vec<&str> = all.iter().map(|c| c.as_str()).collect();
    assert_eq!(
        names,
        [
            "not_granted",
            "pending",
            "refused",
            "revoked",
            "args",
            "exec_missing",
            "limit",
            "timeout",
            "sandbox"
        ]
    );
}
