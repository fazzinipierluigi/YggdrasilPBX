//! `ServerScripts`, sonda e limitatore (spec degli script, §9, §10.5, §14.4,
//! §15, §18): `muspell` vero da `YGGDRASIL_TEST_MUSPELL` (impostata da
//! `packaging/dev/test.sh`; senza, i test falliscono), server HTTP di prova
//! sul loopback con la politica dei test di `webhooks::net`. I casi di
//! protocollo usano un finto `muspell` in shell, che supera la sonda come
//! quello vero: nessuna scorciatoia per dichiarare disponibile l'isolamento.

use crate::config_v1::capture_logs;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures::future::BoxFuture;
use mongodb::bson::DateTime;
use mongodb::bson::oid::ObjectId;
use serde_json::{Value, json};
use yggdrasil_heimdall::error::StepErrorCode;
use yggdrasil_heimdall::ports::{ScriptFailure, ScriptOutcome, ScriptPort, ScriptRun, SecretPort};
use yggdrasil_heimdall::scripts::{Script, code_sha256};
use yggdrasil_server::flows::script_port::{ScriptSource, ServerScripts};
use yggdrasil_server::scripts::ScriptsShared;
use yggdrasil_server::scripts::db::audit::DbAuditSink;
use yggdrasil_server::scripts::exec::ExecApprovalSource;
use yggdrasil_server::scripts::limiter::ScriptLimiter;
use yggdrasil_server::scripts::sandbox::SandboxState;
use yggdrasil_server::webhooks::WebhooksShared;
use yggdrasil_server::webhooks::net::DestinationPolicy;
use yggdrasil_vault::{SecretKind, SecretValue};
use yggdrasil_wire::scripts::{
    ApprovalStatus, CredentialGrant, CredentialMode, Language, NetworkGrant, Scheme,
};
use zeroize::Zeroizing;

pub(crate) const SECRET: &str = "SEGRETO-SCRIPT-41c7e2";
pub(crate) const OTHER_SECRET: &str = "ALTRO-SEGRETO-9d02b5";
pub(crate) const SECRET_ID: &str = "6760a1b2c3d4e5f607182930";
pub(crate) const OTHER_SECRET_ID: &str = "6760a1b2c3d4e5f607182931";
/// Un valore con i caratteri che JSON e percent-encoding trasformano.
pub(crate) const ODD_SECRET: &str = "ab/cd+\u{e8}\"x\\y\u{1f600}";
pub(crate) const ODD_SECRET_ID: &str = "6760a1b2c3d4e5f607182932";
/// Una parte di [`SECRET`]: mascherata per prima non deve lasciarne il resto.
const INNER_SECRET: &str = "SEGRETO-SCRIPT";
const INNER_SECRET_ID: &str = "6760a1b2c3d4e5f607182933";

// ------------------------------------------------------------ ambiente ----

pub(crate) fn muspell() -> PathBuf {
    PathBuf::from(
        std::env::var("YGGDRASIL_TEST_MUSPELL")
            .expect("YGGDRASIL_TEST_MUSPELL mancante: lanciare con packaging/dev/test.sh"),
    )
}

/// Cartella dei dati con `vault/master.key`, come in produzione.
pub(crate) fn data_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("vault")).unwrap();
    let key = dir.path().join("vault/master.key");
    std::fs::write(&key, b"chiave di prova").unwrap();
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
    dir
}

/// Stato degli script dopo una sonda riuscita di `program`.
pub(crate) async fn probed(program: PathBuf, dir: &Path) -> ScriptsShared {
    let sandbox = SandboxState::new(program, dir.join("vault/master.key"));
    let status = sandbox.probe_now().await;
    assert!(status.available, "sonda non riuscita: {status:?}");
    assert!(status.abi.is_some_and(|abi| abi >= 1));
    ScriptsShared {
        sandbox,
        limiter: ScriptLimiter::default(),
        ..Default::default()
    }
}

/// Loopback ammesso; ogni `*.test` al loopback IPv4, `v6.test` a `::1`.
pub(crate) fn webhooks() -> WebhooksShared {
    let shared = WebhooksShared::default();
    shared.set_policy(DestinationPolicy {
        allow_loopback: true,
        lookup: Some(Arc::new(|name: &str| {
            let ip: IpAddr = if name == "v6.test" {
                IpAddr::V6(Ipv6Addr::LOCALHOST)
            } else if name.ends_with(".test") {
                IpAddr::V4(Ipv4Addr::LOCALHOST)
            } else {
                return None;
            };
            Some(vec![ip])
        })),
        ..DestinationPolicy::default()
    });
    shared
}

/// Gli script del test, in memoria.
#[derive(Default)]
struct MemScripts(Mutex<HashMap<String, Script>>);

impl ScriptSource for MemScripts {
    fn find<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<Script>, ()>> {
        Box::pin(async move { Ok(self.0.lock().unwrap().get(id).cloned()) })
    }
}

/// Il portafoglio del test: `SECRET_ID` → [`SECRET`], `OTHER_SECRET_ID` →
/// [`OTHER_SECRET`].
pub(crate) struct MemSecrets;

impl SecretPort for MemSecrets {
    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>> {
        Box::pin(async move {
            let value = match id {
                SECRET_ID => SECRET,
                OTHER_SECRET_ID => OTHER_SECRET,
                ODD_SECRET_ID => ODD_SECRET,
                INNER_SECRET_ID => INNER_SECRET,
                _ => return Err(()),
            };
            Ok(SecretValue {
                kind: SecretKind::Token,
                username: None,
                value: Zeroizing::new(value.to_string()),
            })
        })
    }
}

/// Un portafoglio che va in panico (dopo un attimo, per lasciare al test il
/// tempo di vedere il processo): simula il panico del task della corsa.
struct PanicSecrets;

impl SecretPort for PanicSecrets {
    fn resolve<'a>(&'a self, _id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            panic!("panico di prova nel portafoglio")
        })
    }
}

pub(crate) fn grant(host: &str, scheme: Scheme, port: Option<u16>) -> NetworkGrant {
    NetworkGrant {
        host: host.to_string(),
        scheme,
        port,
    }
}

pub(crate) fn credential(
    name: &str,
    secret_id: &str,
    mode: CredentialMode,
    hosts: &[&str],
) -> CredentialGrant {
    CredentialGrant {
        name: name.to_string(),
        secret_id: secret_id.to_string(),
        mode,
        hosts: hosts.iter().map(|h| (*h).to_string()).collect(),
    }
}

pub(crate) fn script(
    code: &str,
    network: Vec<NetworkGrant>,
    credentials: Vec<CredentialGrant>,
) -> Script {
    let now = DateTime::now();
    Script {
        id: ObjectId::new(),
        name: "prova".to_string(),
        description: String::new(),
        language: Language::Javascript,
        code: code.to_string(),
        code_sha256: code_sha256(code),
        revision: 3,
        network,
        credentials,
        exec: Vec::new(),
        databases: vec![],
        unchecked: false,
        created_at: now,
        updated_at: now,
        updated_by: "test".to_string(),
    }
}

/// La porta del tenant `acme` con il solo `script` e il portafoglio dato.
pub(crate) fn port_with(
    shared: &ScriptsShared,
    script: &Script,
    secrets: Arc<dyn SecretPort>,
) -> ServerScripts {
    let source = MemScripts::default();
    source
        .0
        .lock()
        .unwrap()
        .insert(script.id.to_hex(), script.clone());
    ServerScripts {
        tenant: "acme".to_string(),
        scripts: shared.clone(),
        source: Arc::new(source),
        secrets,
        webhooks: webhooks(),
        approvals: Arc::new(NoApprovals),
        timezone: "Europe/Rome".to_string(),
        audit: Arc::new(crate::script_port::NoDbAudit),
    }
}

/// Audit delle scritture sui database che accetta ogni voce (questi test non
/// toccano database).
pub(crate) struct NoDbAudit;

impl DbAuditSink for NoDbAudit {
    fn record<'a>(
        &'a self,
        _tenant: &'a str,
        _user: &'a str,
        _subject: &'a str,
    ) -> BoxFuture<'a, Result<(), ()>> {
        Box::pin(async { Ok(()) })
    }
}

/// Nessun record di approvazione: ogni `exec` è `not_granted`.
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

pub(crate) fn port(shared: &ScriptsShared, script: &Script) -> ServerScripts {
    port_with(shared, script, Arc::new(MemSecrets))
}

pub(crate) fn request(script: &Script, outputs: &[&str]) -> ScriptRun {
    ScriptRun {
        script_id: script.id.to_hex(),
        vars: [("caller.number".to_string(), "3990001122".to_string())].into(),
        outputs: outputs.iter().map(|o| (*o).to_string()).collect(),
        destinations: Vec::new(),
        origin: yggdrasil_heimdall::ports::ScriptOrigin::Actuator {
            name: "a1".to_string(),
            run_id: "6760a1b2c3d4e5f607182930".to_string(),
        },
    }
}

#[allow(clippy::result_large_err)]
pub(crate) async fn run(
    port: &ServerScripts,
    script: &Script,
    outputs: &[&str],
    timeout: Duration,
) -> Result<ScriptOutcome, ScriptFailure> {
    port.run(request(script, outputs), timeout).await
}

/// Lo script fa le richieste `reqs` (oggetti di `http.request`) e
/// restituisce in `esito` lo stato o il codice d'errore di ognuna.
fn requests_script(reqs: &Value) -> String {
    format!(
        r#"const REQS = {reqs};
function main(vars) {{
  const out = [];
  for (const q of REQS) {{
    try {{ const r = http.request(q); out.push(String(r.status)); }}
    catch (e) {{ out.push(e.code === undefined ? "eccezione" : e.code); }}
  }}
  return {{ vars: {{ esito: out.join(",") }} }};
}}"#
    )
}

pub(crate) fn esito(outcome: &Result<ScriptOutcome, ScriptFailure>) -> String {
    match outcome {
        Ok(outcome) => outcome.vars.get("esito").cloned().unwrap_or_default(),
        Err(failure) => panic!("corsa fallita: {failure:?} {:?}", failure.record.error),
    }
}

pub(crate) const STEP: Duration = Duration::from_secs(10);

// ------------------------------------------------- server HTTP di prova ----

#[derive(Clone)]
pub(crate) struct Seen {
    /// `Authorization` delle richieste a `/seen`.
    pub(crate) auth: Arc<Mutex<Vec<String>>>,
    /// Richieste ricevute su qualunque percorso.
    pub(crate) hits: Arc<AtomicUsize>,
    /// Richieste ricevute su `/ok`.
    pub(crate) ok_hits: Arc<AtomicUsize>,
    /// Richieste in attesa su `/hold` e il cancello che le libera.
    pub(crate) held: Arc<AtomicUsize>,
    pub(crate) gate: Arc<tokio::sync::Semaphore>,
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            auth: Arc::default(),
            hits: Arc::default(),
            ok_hits: Arc::default(),
            held: Arc::default(),
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
        }
    }
}

async fn ok(State(seen): State<Seen>) -> Response {
    seen.ok_hits.fetch_add(1, Ordering::SeqCst);
    ([("x-prova", "1")], "ciao").into_response()
}

async fn seen_auth(State(seen): State<Seen>, request: Request) -> StatusCode {
    let auth = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    seen.auth.lock().unwrap().push(auth);
    StatusCode::OK
}

/// Rimanda `Authorization` e `X-Api-Key` nel corpo e in `X-Echo`.
async fn echo(request: Request) -> Response {
    let get = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string()
    };
    let text = format!("{}|{}", get("authorization"), get("x-api-key"));
    ([("x-echo", text.clone())], text).into_response()
}

/// `text` come lo scrive `json_encode` di PHP (`\/`, non ASCII come
/// `\uXXXX`), con l'esadecimale minuscolo o maiuscolo.
pub(crate) fn php_json(text: &str, upper: bool) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            c if c.is_ascii() => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let hex = format!("{unit:04x}");
                    out.push_str("\\u");
                    out.push_str(&if upper { hex.to_uppercase() } else { hex });
                }
            }
        }
    }
    out
}

/// Rimanda il parametro `k` della query: in JSON alla PHP (minuscolo e
/// maiuscolo), in JSON con i soli `\"` e `\\` (serde), e la query così com'è
/// (percent-encoded); in `X-Echo` la forma PHP.
async fn echo_forms(request: Request) -> Response {
    let query = request.uri().query().unwrap_or_default().to_string();
    let raw = query.strip_prefix("k=").unwrap_or_default();
    let value = percent_encoding::percent_decode_str(raw)
        .decode_utf8_lossy()
        .into_owned();
    let serde_form = serde_json::to_string(&value).unwrap();
    let serde_form = serde_form.trim_matches('"');
    let body = format!(
        "{}|{}|{}|{query}",
        php_json(&value, false),
        php_json(&value, true),
        serde_form
    );
    ([("x-echo", php_json(&value, false))], body).into_response()
}

/// Il valore di `Accept-Encoding` ricevuto.
async fn accept_encoding(request: Request) -> String {
    request
        .headers()
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("-")
        .to_string()
}

/// Una risposta che si dichiara compressa (con il segreto nel corpo).
async fn gzipped() -> Response {
    (
        [(header::CONTENT_ENCODING, "gzip")],
        format!("valore: {SECRET}"),
    )
        .into_response()
}

/// Il valore del segreto senza che la richiesta lo porti.
async fn leak() -> String {
    format!("valore: {SECRET}")
}

async fn redirect() -> Response {
    (StatusCode::FOUND, [(header::LOCATION, "/ok")], "").into_response()
}

async fn big() -> String {
    "x".repeat(300 * 1024)
}

async fn slow() -> &'static str {
    tokio::time::sleep(Duration::from_secs(10)).await;
    "tardi"
}

async fn hold(State(seen): State<Seen>) -> &'static str {
    seen.held.fetch_add(1, Ordering::SeqCst);
    if let Ok(permit) = seen.gate.acquire().await {
        permit.forget();
    }
    "fatto"
}

async fn count(
    State(seen): State<Seen>,
    request: Request,
    next: axum::middleware::Next,
) -> Response {
    seen.hits.fetch_add(1, Ordering::SeqCst);
    next.run(request).await
}

fn app(seen: Seen) -> Router {
    Router::new()
        .route("/ok", get(ok))
        .route("/seen", get(seen_auth))
        .route("/echo", get(echo))
        .route("/leak", get(leak))
        .route("/echo-forms", get(echo_forms))
        .route("/accept-encoding", get(accept_encoding))
        .route("/gzip", get(gzipped))
        .route("/redirect", get(redirect))
        .route("/big", get(big))
        .route("/slow", get(slow))
        .route("/hold", get(hold))
        .layer(axum::middleware::from_fn_with_state(seen.clone(), count))
        .with_state(seen)
}

pub(crate) async fn serve_on(addr: SocketAddr, seen: Seen) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app(seen)).await;
    });
    addr
}

pub(crate) async fn serve(seen: Seen) -> u16 {
    serve_on((Ipv4Addr::LOCALHOST, 0).into(), seen).await.port()
}

// --------------------------------------------------- processi del test ----

/// `(pid, ppid, pgrp, stato, nome)` di ogni processo.
pub(crate) fn processes() -> Vec<(i32, i32, i32, String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return out;
    };
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let name = stat[open + 1..close].to_string();
        let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        if fields.len() < 3 {
            continue;
        }
        let (Ok(ppid), Ok(pgrp)) = (fields[1].parse(), fields[2].parse()) else {
            continue;
        };
        out.push((pid, ppid, pgrp, fields[0].to_string(), name));
    }
    out
}

/// Gruppi dei processi `muspell` vivi figli di questo processo di prova.
pub(crate) fn muspell_groups() -> Vec<i32> {
    let me = i32::try_from(std::process::id()).unwrap();
    processes()
        .into_iter()
        .filter(|(_, ppid, _, state, name)| *ppid == me && state != "Z" && name == "muspell")
        .map(|(_, _, pgrp, _, _)| pgrp)
        .collect()
}

/// Processi vivi (non zombie) del gruppo `pgid`.
pub(crate) fn group_members(pgid: i32) -> usize {
    processes()
        .into_iter()
        .filter(|(_, _, pgrp, state, _)| *pgrp == pgid && state != "Z")
        .count()
}

pub(crate) async fn wait_for(mut condition: impl FnMut() -> bool, limit: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        if condition() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    condition()
}

/// Attende un `muspell` vivo e ne restituisce il gruppo.
pub(crate) async fn one_muspell_group() -> i32 {
    let mut found = None;
    assert!(
        wait_for(
            || {
                found = muspell_groups().first().copied();
                found.is_some()
            },
            Duration::from_secs(5)
        )
        .await,
        "muspell non avviato"
    );
    found.unwrap()
}

pub(crate) async fn assert_group_gone(pgid: i32) {
    assert!(
        wait_for(|| group_members(pgid) == 0, Duration::from_secs(1)).await,
        "processi del gruppo {pgid} ancora vivi dopo 1 s"
    );
}

// ------------------------------------------------------- finto muspell ----

/// Cornice del protocollo come argomento di `printf` (ogni byte in ottale).
pub(crate) fn printf_frame(msg: &Value) -> String {
    let json = serde_json::to_vec(msg).unwrap();
    let mut bytes = u32::try_from(json.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&json);
    let escaped: String = bytes.iter().map(|b| format!("\\{b:03o}")).collect();
    format!("printf '{escaped}'")
}

pub(crate) fn ready_frame() -> String {
    printf_frame(&json!({ "t": "ready", "landlock_abi": 6, "seccomp": true, "no_new_privs": true }))
}

/// Un finto `muspell` (file `muspell` in una cartella propria) che supera la
/// sonda come quello vero (`ready` con le due `open` rifiutate, poi morte
/// per SIGSYS) e nel modo `run` esegue `run_body`. Lo `head` iniziale attende
/// `init`.
pub(crate) fn fake_muspell(dir: &Path, data: &Path, run_body: &str) -> PathBuf {
    let probe = printf_frame(&json!({
        "t": "ready", "landlock_abi": 6, "seccomp": true, "no_new_privs": true,
        "probe": [
            { "path": data.join("vault/master.key").to_string_lossy(), "errno": 13 },
            { "path": "/etc/passwd", "errno": 13 }
        ]
    }));
    let text = format!(
        "#!/bin/sh\nulimit -c 0\ncase \"$1\" in\nprobe)\n/usr/bin/head -c 4 >/dev/null\n{probe}\nkill -s SYS $$\n;;\nrun)\n{run_body}\n;;\nesac\n"
    );
    let path = dir.join("muspell");
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

pub(crate) async fn fake_shared(
    run_body: &str,
) -> (tempfile::TempDir, tempfile::TempDir, ScriptsShared) {
    let data = data_dir();
    let bin = tempfile::tempdir().unwrap();
    let program = fake_muspell(bin.path(), data.path(), run_body);
    let shared = probed(program, data.path()).await;
    (data, bin, shared)
}

// ---------------------------------------------------------------- rete ----

#[tokio::test]
async fn host_not_granted() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = script(
        &requests_script(&json!([
            { "url": format!("http://other.test:{port_no}/ok") },
            { "url": format!("http://svc.test:{port_no}/ok") }
        ])),
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    assert_eq!(esito(&outcome), "not_granted,200");
    assert_eq!(seen.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn port_or_scheme_mismatch_not_granted() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = script(
        &requests_script(&json!([
            { "url": format!("https://svc.test:{port_no}/ok") },
            { "url": format!("http://svc.test:{}/ok", port_no.wrapping_add(1)) },
            { "url": format!("ftp://svc.test:{port_no}/ok") },
            { "url": format!("http://svc.test:{port_no}/ok") }
        ])),
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    assert_eq!(
        esito(&outcome),
        "not_granted,not_granted,invalid_request,200"
    );
    assert_eq!(seen.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn grant_match_after_normalisation() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let v6 = serve_on((Ipv6Addr::LOCALHOST, 0).into(), seen.clone())
        .await
        .port();
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = script(
        &requests_script(&json!([
            { "url": format!("HTTP://SVC.TEST.:{port_no}/ok") },
            { "url": format!("http://user@svc.test:{port_no}/ok") },
            { "url": format!("http://[::1]:{v6}/ok") },
            { "url": format!("http://v6.test:{v6}/ok") },
            { "url": "http://imp.test:80/ok" }
        ])),
        vec![
            grant("svc.test", Scheme::Http, Some(port_no)),
            grant("::1", Scheme::Http, Some(v6)),
            grant("v6.test", Scheme::Http, Some(v6)),
            // Porta implicita: 80 per `http`.
            grant("imp.test", Scheme::Http, None),
        ],
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    let codes: Vec<String> = esito(&outcome).split(',').map(str::to_string).collect();
    assert_eq!(codes[..4], ["200", "invalid_request", "200", "200"]);
    // La porta implicita corrisponde al permesso: la richiesta parte (e
    // l'esito dipende da cosa ascolta sulla 80), mai `not_granted`.
    assert_ne!(codes[4], "not_granted");
    assert_ne!(codes[4], "invalid_request");
}

#[tokio::test]
async fn credential_only_to_its_hosts() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = script(
        &requests_script(&json!([
            { "url": format!("http://other.test:{port_no}/seen"), "credential": "crm" },
            { "url": format!("http://svc.test:{port_no}/seen"), "credential": "sconosciuta" },
            { "url": format!("http://svc.test:{port_no}/seen"), "credential": "crm",
              "headers": { "authorization": "mio" } },
            { "url": format!("http://svc.test:{port_no}/seen"), "credential": "crm" }
        ])),
        vec![
            grant("svc.test", Scheme::Http, Some(port_no)),
            grant("other.test", Scheme::Http, Some(port_no)),
        ],
        vec![credential(
            "crm",
            SECRET_ID,
            CredentialMode::Bearer,
            &["svc.test"],
        )],
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    assert_eq!(
        esito(&outcome),
        "not_granted,not_granted,invalid_request,200"
    );
    assert_eq!(*seen.auth.lock().unwrap(), vec![format!("Bearer {SECRET}")]);
}

#[tokio::test]
async fn echo_masked_in_body_and_headers() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let code = format!(
        r##"function main(vars) {{
  const r = http.request({{ url: "http://svc.test:{port_no}/echo", credential: "crm" }});
  const k = http.request({{ url: "http://svc.test:{port_no}/echo", credential: "key" }});
  log.info(r.body + " " + k.body);
  return {{ vars: {{ corpo: r.body + "#" + k.body, eco: r.headers["x-echo"] + "#" + k.headers["x-echo"] }} }};
}}"##
    );
    let s = script(
        &code,
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        vec![
            credential("crm", SECRET_ID, CredentialMode::Bearer, &["svc.test"]),
            credential(
                "key",
                OTHER_SECRET_ID,
                CredentialMode::Header {
                    header_name: "X-Api-Key".to_string(),
                },
                &["svc.test"],
            ),
        ],
    );
    let outcome = run(&port(&shared, &s), &s, &["corpo", "eco"], STEP)
        .await
        .unwrap();
    let corpo = &outcome.vars["corpo"];
    let eco = &outcome.vars["eco"];
    assert_eq!(corpo, "Bearer ***|#|***");
    assert_eq!(eco, "Bearer ***|#|***");
    let record = serde_json::to_string(&outcome.record).unwrap();
    for text in [corpo.as_str(), eco.as_str(), record.as_str()] {
        assert!(
            !text.contains(SECRET) && !text.contains(OTHER_SECRET),
            "{text}"
        );
    }
    assert!(record.contains("***"));
    assert_eq!(outcome.record.http.len(), 2);
    assert_eq!(outcome.record.http[0].credential.as_deref(), Some("crm"));
}

/// Il valore rimandato in JSON (`\/`, `\uXXXX`, `\"`, `\\`) o
/// percent-encoded non arriva allo script.
#[tokio::test]
async fn echo_masked_json_escaped() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let code = format!(
        r#"function main(vars) {{
  const r = http.request({{ url: "http://svc.test:{port_no}/echo-forms", credential: "odd" }});
  return {{ vars: {{ corpo: r.body, eco: r.headers["x-echo"] }} }};
}}"#
    );
    let s = script(
        &code,
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        vec![credential(
            "odd",
            ODD_SECRET_ID,
            CredentialMode::Query {
                param: "k".to_string(),
            },
            &["svc.test"],
        )],
    );
    let outcome = run(&port(&shared, &s), &s, &["corpo", "eco"], STEP)
        .await
        .unwrap();
    assert_eq!(outcome.vars["corpo"], "***|***|***|k=***");
    assert_eq!(outcome.vars["eco"], "***");
    let record = serde_json::to_string(&outcome.record).unwrap();
    let forms = [
        ODD_SECRET.to_string(),
        php_json(ODD_SECRET, false),
        php_json(ODD_SECRET, true),
        "ab/cd".to_string(),
        "ab\\/cd".to_string(),
        "ab%2Fcd".to_string(),
    ];
    for text in [&outcome.vars["corpo"], &outcome.vars["eco"], &record] {
        for form in &forms {
            assert!(!text.contains(form.as_str()), "{text}");
        }
    }
}

/// Due credenziali, una dentro l'altra, risolte con la più corta per
/// prima: l'eco della più lunga è mascherata per intero.
#[tokio::test]
async fn nested_credentials_masked_whole() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let code = format!(
        r#"function main(vars) {{
  http.request({{ url: "http://svc.test:{port_no}/ok", credential: "corto" }});
  const r = http.request({{ url: "http://svc.test:{port_no}/echo", credential: "crm" }});
  return {{ vars: {{ corpo: r.body }} }};
}}"#
    );
    let s = script(
        &code,
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        vec![
            credential(
                "corto",
                INNER_SECRET_ID,
                CredentialMode::Bearer,
                &["svc.test"],
            ),
            credential("crm", SECRET_ID, CredentialMode::Bearer, &["svc.test"]),
        ],
    );
    let outcome = run(&port(&shared, &s), &s, &["corpo"], STEP).await.unwrap();
    assert_eq!(outcome.vars["corpo"], "Bearer ***|");
}

/// Lo script non sceglie `Accept-Encoding`; il server chiede `identity` e
/// rifiuta una risposta compressa (la maschera non vedrebbe il segreto).
#[tokio::test]
async fn compressed_reply_refused() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let code = format!(
        r#"function main(vars) {{
  const out = [];
  try {{ http.request({{ url: "http://svc.test:{port_no}/ok", headers: {{ "Accept-Encoding": "gzip" }} }}); out.push("inviata"); }}
  catch (e) {{ out.push(e.code); }}
  out.push(http.request({{ url: "http://svc.test:{port_no}/accept-encoding" }}).body);
  try {{ const r = http.request({{ url: "http://svc.test:{port_no}/gzip", credential: "crm" }}); out.push(r.body); }}
  catch (e) {{ out.push(e.code); }}
  return {{ vars: {{ esito: out.join(",") }} }};
}}"#
    );
    let s = script(
        &code,
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        vec![credential(
            "crm",
            SECRET_ID,
            CredentialMode::Bearer,
            &["svc.test"],
        )],
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    assert_eq!(esito(&outcome), "invalid_request,identity,network");
    let record = outcome.unwrap().record;
    assert_eq!(seen.ok_hits.load(Ordering::SeqCst), 0);
    assert_eq!(record.http[2].error.as_deref(), Some("network"));
    assert!(!serde_json::to_string(&record).unwrap().contains(SECRET));
}

#[tokio::test]
async fn earlier_credential_masked_in_later_reply() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let code = format!(
        r#"function main(vars) {{
  http.request({{ url: "http://svc.test:{port_no}/ok", credential: "crm" }});
  const r = http.request({{ url: "http://svc.test:{port_no}/leak" }});
  return {{ vars: {{ corpo: r.body }} }};
}}"#
    );
    let s = script(
        &code,
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        vec![credential(
            "crm",
            SECRET_ID,
            CredentialMode::Query {
                param: "k".to_string(),
            },
            &["svc.test"],
        )],
    );
    let outcome = run(&port(&shared, &s), &s, &["corpo"], STEP).await.unwrap();
    assert_eq!(outcome.vars["corpo"], "valore: ***");
}

#[tokio::test]
async fn error_text_never_carries_secret() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let code = format!(
        r#"function main(vars) {{
  http.request({{ url: "http://svc.test:{port_no}/ok", credential: "crm" }});
  const r = http.request({{ url: "http://svc.test:{port_no}/leak" }});
  log.warn(r.body);
  throw new Error("fallito: " + r.body);
}}"#
    );
    let s = script(
        &code,
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        vec![credential(
            "crm",
            SECRET_ID,
            CredentialMode::Bearer,
            &["svc.test"],
        )],
    );
    let failure = run(&port(&shared, &s), &s, &[], STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Script);
    let error = failure.record.error.clone().unwrap();
    assert_eq!(error.kind, "exception");
    let message = error.message.unwrap();
    assert!(
        message.contains("***") && !message.contains(SECRET),
        "{message}"
    );
    let record = serde_json::to_string(&failure.record).unwrap();
    assert!(!record.contains(SECRET));
    assert_eq!(failure.record.logs.len(), 1);
}

#[tokio::test]
async fn redirect_not_followed() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let code = format!(
        r#"function main(vars) {{
  const r = http.request({{ url: "http://svc.test:{port_no}/redirect" }});
  return {{ vars: {{ esito: r.status + " " + r.headers["location"] }} }};
}}"#
    );
    let s = script(
        &code,
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    assert_eq!(esito(&outcome), "302 /ok");
    assert_eq!(seen.ok_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn response_over_256_kib_too_large() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = script(
        &requests_script(&json!([{ "url": format!("http://svc.test:{port_no}/big") }])),
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    assert_eq!(esito(&outcome), "too_large");
    let http = &outcome.unwrap().record.http;
    assert_eq!(http[0].error.as_deref(), Some("too_large"));
}

#[tokio::test]
async fn eleventh_request_limit() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let reqs: Vec<Value> = (0..11)
        .map(|_| json!({ "url": format!("http://svc.test:{port_no}/ok?q=3990001122#f") }))
        .collect();
    let s = script(
        &requests_script(&Value::Array(reqs)),
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    let mut expected = vec!["200"; 10];
    expected.push("limit");
    assert_eq!(esito(&outcome), expected.join(","));
    assert_eq!(seen.hits.load(Ordering::SeqCst), 10);
    let record = outcome.unwrap().record;
    assert_eq!(record.http.len(), 10);
    // URL senza query né frammento.
    assert_eq!(
        record.http[0].url.as_deref(),
        Some(format!("http://svc.test:{port_no}/ok").as_str())
    );
}

// ---------------------------------------------------- tempi e processi ----

fn slow_script(port_no: u16) -> Script {
    script(
        &format!(
            r#"function main(vars) {{
  http.request({{ url: "http://svc.test:{port_no}/slow" }});
  return {{ vars: {{ esito: "arrivato" }} }};
}}"#
        ),
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        vec![credential(
            "crm",
            SECRET_ID,
            CredentialMode::Bearer,
            &["svc.test"],
        )],
    )
}

#[tokio::test]
async fn slow_response_times_out_step() {
    let port_no = serve(Seen::default()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = slow_script(port_no);
    let started = Instant::now();
    let failure = run(&port(&shared, &s), &s, &["esito"], Duration::from_secs(1))
        .await
        .unwrap_err();
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(failure.code, StepErrorCode::Timeout);
    // Il registro tiene nome, revisione e impronta anche per il tempo scaduto.
    assert_eq!(failure.record.name, "prova");
    assert_eq!(failure.record.revision, 3);
    assert_eq!(failure.record.sha, s.code_sha256[..12]);
    // La richiesta ancora in volo resta nel registro, scaduta.
    assert_eq!(failure.record.http.len(), 1, "{:?}", failure.record.http);
    let entry = &failure.record.http[0];
    assert_eq!(entry.method, "GET");
    assert_eq!(
        entry.url.as_deref(),
        Some(format!("http://svc.test:{port_no}/slow").as_str())
    );
    assert_eq!(entry.error.as_deref(), Some("timeout"));
    assert_eq!(entry.status, None);
    assert!(entry.duration_ms > 0);
    assert!(wait_for(|| muspell_groups().is_empty(), Duration::from_secs(1)).await);
}

/// Un risultato che arriva poco prima della scadenza non si perde: le attese
/// dopo l'ultimo messaggio restano dentro il tempo del passo, che il motore
/// applica con `tokio::time::timeout`.
#[tokio::test]
async fn result_just_before_deadline_is_kept() {
    let result =
        printf_frame(&json!({ "t": "result", "vars": { "esito": "x" }, "destination": null }));
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{}\n/usr/bin/sleep 1.84\n{result}\n/usr/bin/sleep 30",
        ready_frame()
    );
    let (_data, _bin, shared) = fake_shared(&body).await;
    let s = script("function main(vars) {}", Vec::new(), Vec::new());
    let step = Duration::from_secs(2);
    let outcome = tokio::time::timeout(step, run(&port(&shared, &s), &s, &["esito"], step))
        .await
        .expect("il passo ha superato il suo tempo");
    assert_eq!(esito(&outcome), "x");
    assert!(wait_for(|| muspell_groups().is_empty(), Duration::from_secs(1)).await);
}

#[tokio::test]
async fn group_killed_on_every_exit() {
    let port_no = serve(Seen::default()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = slow_script(port_no);

    // Tempo del passo.
    let p = Arc::new(port(&shared, &s));
    let task = {
        let (p, s) = (p.clone(), s.clone());
        tokio::spawn(async move { run(&p, &s, &["esito"], Duration::from_secs(1)).await })
    };
    let pgid = one_muspell_group().await;
    assert_eq!(
        task.await.unwrap().unwrap_err().code,
        StepErrorCode::Timeout
    );
    assert_group_gone(pgid).await;

    // Caduta del futuro (riaggancio, tempo complessivo).
    let task = {
        let (p, s) = (p.clone(), s.clone());
        tokio::spawn(async move { run(&p, &s, &["esito"], STEP).await })
    };
    let pgid = one_muspell_group().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_group_gone(pgid).await;

    // Panico del task: il portafoglio va in panico mentre `muspell` aspetta.
    let code = format!(
        r#"function main(vars) {{
  http.request({{ url: "http://svc.test:{port_no}/ok", credential: "crm" }});
}}"#
    );
    let panicking = script(
        &code,
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        vec![credential(
            "crm",
            SECRET_ID,
            CredentialMode::Bearer,
            &["svc.test"],
        )],
    );
    let p = Arc::new(port_with(&shared, &panicking, Arc::new(PanicSecrets)));
    let task = {
        let s = panicking.clone();
        tokio::spawn(async move { run(&p, &s, &[], STEP).await })
    };
    let pgid = one_muspell_group().await;
    assert!(task.await.unwrap_err().is_panic());
    assert_group_gone(pgid).await;
}

#[tokio::test]
async fn limiter_ninth_waits() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = script(
        &format!(
            r#"function main(vars) {{
  http.request({{ url: "http://svc.test:{port_no}/hold" }});
}}"#
        ),
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let p = Arc::new(port(&shared, &s));
    let tasks: Vec<_> = (0..9)
        .map(|_| {
            let (p, s) = (p.clone(), s.clone());
            tokio::spawn(async move { run(&p, &s, &[], STEP).await })
        })
        .collect();
    assert!(
        wait_for(
            || seen.held.load(Ordering::SeqCst) == 8,
            Duration::from_secs(5)
        )
        .await,
        "otto corse non arrivate"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    // La nona aspetta un posto: niente processo, niente richiesta.
    assert_eq!(seen.held.load(Ordering::SeqCst), 8);
    assert_eq!(muspell_groups().len(), 8);
    seen.gate.add_permits(1);
    assert!(
        wait_for(
            || seen.held.load(Ordering::SeqCst) == 9,
            Duration::from_secs(5)
        )
        .await,
        "la nona non è partita quando una è finita"
    );
    seen.gate.add_permits(8);
    for task in tasks {
        assert!(task.await.unwrap().is_ok());
    }
}

// ---------------------------------------------------------- isolamento ----

#[tokio::test]
async fn unavailable_sandbox_never_spawns() {
    let data = data_dir();
    let bin = tempfile::tempdir().unwrap();
    let marker = bin.path().join("avviato");
    // La sonda non riceve `ready`: isolamento non disponibile.
    let program = bin.path().join("muspell");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\ncase \"$1\" in\nprobe) exit 0 ;;\n*) : > '{}' ;;\nesac\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sandbox = SandboxState::new(program, data.path().join("vault/master.key"));
    let status = sandbox.probe_now().await;
    assert!(!status.available);
    assert!(status.reason.is_some());
    assert!(!marker.exists(), "la sonda non usa il modo run");

    let s = script("function main(vars) {}", Vec::new(), Vec::new());
    for sandbox in [sandbox, SandboxState::default()] {
        assert!(!sandbox.status().available);
        let shared = ScriptsShared {
            sandbox,
            limiter: ScriptLimiter::default(),
            ..Default::default()
        };
        let failure = run(&port(&shared, &s), &s, &[], STEP).await.unwrap_err();
        assert_eq!(failure.code, StepErrorCode::Sandbox);
        assert_eq!(failure.record.error.unwrap().kind, "sandbox");
        assert_eq!(failure.record.name, "prova");
    }
    assert!(!marker.exists(), "muspell run avviato senza isolamento");
}

#[tokio::test]
async fn real_probe_and_script_run() {
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = script(
        r#"function main(vars) { log.info("ciao"); return { vars: { esito: "n" + vars["caller.number"].length } }; }"#,
        Vec::new(),
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await.unwrap();
    assert_eq!(outcome.vars["esito"], "n10");
    assert_eq!(outcome.record.logs.len(), 1);
    assert_eq!(outcome.record.id, s.id.to_hex());
}

#[tokio::test]
async fn ready_required_before_anything() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let http = printf_frame(&json!({
        "t": "http", "id": 1, "method": "GET",
        "url": format!("http://svc.test:{port_no}/ok"), "headers": [], "timeout_ms": 1000
    }));
    let result =
        printf_frame(&json!({ "t": "result", "vars": { "esito": "x" }, "destination": null }));
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{http}\n{result}\n{}\n/usr/bin/sleep 30",
        ready_frame()
    );
    let (_data, _bin, shared) = fake_shared(&body).await;
    let s = script(
        "function main(vars) {}",
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let started = Instant::now();
    let failure = run(&port(&shared, &s), &s, &["esito"], STEP)
        .await
        .unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Sandbox);
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(seen.hits.load(Ordering::SeqCst), 0);
    assert!(wait_for(|| muspell_groups().is_empty(), Duration::from_secs(1)).await);
}

#[tokio::test]
async fn oversized_frame_kills() {
    // Lunghezza dichiarata 2 MiB, oltre il massimo di 1 MiB.
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{}\nprintf '\\000\\040\\000\\000'\n/usr/bin/sleep 30",
        ready_frame()
    );
    let (_data, _bin, shared) = fake_shared(&body).await;
    let s = script("function main(vars) {}", Vec::new(), Vec::new());
    let started = Instant::now();
    let failure = run(&port(&shared, &s), &s, &[], STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Script);
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(wait_for(|| muspell_groups().is_empty(), Duration::from_secs(1)).await);
}

#[tokio::test]
async fn sigsys_is_sandbox_with_warn() {
    let logs = capture_logs();
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{}\nkill -s SYS $$",
        ready_frame()
    );
    let (_data, _bin, shared) = fake_shared(&body).await;
    let s = script("function main(vars) {}", Vec::new(), Vec::new());
    let failure = run(&port(&shared, &s), &s, &[], STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Sandbox);
    let id = s.id.to_hex();
    let text = logs.text();
    assert!(
        text.lines()
            .any(|line| line.contains("WARN") && line.contains("SIGSYS") && line.contains(&id)),
        "nessun warn per SIGSYS"
    );
}

#[tokio::test]
async fn exec_message_answered_not_granted() {
    let bin_out = tempfile::tempdir().unwrap();
    let out = bin_out.path().join("stdin.bin");
    let exec = printf_frame(&json!({ "t": "exec", "id": 7, "grant": "cancello", "args": [] }));
    let result = printf_frame(&json!({ "t": "result", "vars": {}, "destination": null }));
    // Il finto `muspell` manda `result` solo quando la risposta a `exec` è
    // nel file. Lo stdin passa a `cat` dal descrittore 3: dash (il `/bin/sh`
    // di Debian e Ubuntu) dà `/dev/null` come stdin a un comando in
    // background anche con `<&0`, e `cat` non vedeva nulla.
    let body = format!(
        "exec 3<&0\n/usr/bin/cat > '{out}' <&3 2>/dev/null &\n{}\n{exec}\ni=0\nuntil /usr/bin/grep -qa exec_reply '{out}' || [ $i -ge 160 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done\n{result}",
        ready_frame(),
        out = out.display(),
    );
    let (_data, _bin, shared) = fake_shared(&body).await;
    let s = script("function main(vars) {}", Vec::new(), Vec::new());
    let outcome = run(&port(&shared, &s), &s, &[], STEP).await;
    assert!(outcome.is_ok(), "{outcome:?}");
    // Le cornici scritte dal server: `init`, poi la risposta a `exec`.
    let mut frames = Vec::new();
    assert!(
        wait_for(
            || {
                frames = std::fs::read(&out)
                    .map(|bytes| split_frames(&bytes))
                    .unwrap_or_default();
                frames.len() >= 2
            },
            Duration::from_secs(3)
        )
        .await,
        "risposta a exec non scritta"
    );
    assert_eq!(frames[0]["t"], "init");
    assert_eq!(
        frames[1],
        json!({ "t": "exec_reply", "id": 7, "err": { "code": "not_granted" } })
    );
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
