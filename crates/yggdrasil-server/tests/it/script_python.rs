//! Script Python: servizio e API (Fase 5, pezzo 5, spec
//! `2026-12-19-phase5-python-design.md` §14, §15, §16, §19, §22, §26.1).
//!
//! `ServerScripts` con `muspell` vero (`YGGDRASIL_TEST_MUSPELL`) e il server
//! HTTP di prova di [`crate::script_port`]; servizio e v1 con MongoDB del
//! pool (sotto `flock`). La traduzione SIGABRT → `memory` (P10) si prova
//! due volte: con il percorso vero (`list.append` senza fine, che in
//! RustPython cresce con `realloc` e finisce in `abort`; se un giorno
//! l'interprete desse `MemoryError` l'esito resta `memory`) e con un finto
//! `muspell`, che fissa il caso con e senza il testo e il caso JavaScript.

use crate::api_v1_scripts::env;
use crate::script_port::{
    MemSecrets, ODD_SECRET, ODD_SECRET_ID, OTHER_SECRET, OTHER_SECRET_ID, SECRET, SECRET_ID, STEP,
    Seen, assert_group_gone, credential, data_dir, esito, fake_shared, grant, muspell,
    muspell_groups, one_muspell_group, php_json, port, port_with, printf_frame, probed,
    ready_frame, run, script, serve, wait_for,
};
use crate::scripts_service::{Sx, control_records, decide, input, sfx};

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures::future::BoxFuture;
use serde_json::{Value, json};
use yggdrasil_heimdall::error::StepErrorCode;
use yggdrasil_heimdall::limits::{PYTHON_MODULES, PYTHON_VERSION};
use yggdrasil_heimdall::ports::{ScriptPort, ScriptRun, SecretPort};
use yggdrasil_heimdall::scripts::Script;
use yggdrasil_server::api_v1::openapi;
use yggdrasil_server::services::scripts::{self, Language};
use yggdrasil_server::services::{ServiceError, audit};
use yggdrasil_vault::{SecretKind, SecretValue};
use yggdrasil_wire::scripts::{ApprovalStatus, CredentialMode, GrantStatus, Scheme};
use zeroize::Zeroizing;

const IMMUTABLE: &str = "Il linguaggio di uno script non si cambia: crea un nuovo script";
const PY_CODE: &str = "def main(vars):\n    return {\"vars\": {\"moroso\": \"no\"}}\n";
const JS_CODE: &str = "function main(vars) { return { vars: { moroso: \"no\" } }; }";

/// Lo script di prova di `script_port`, in Python.
fn py(
    code: &str,
    network: Vec<yggdrasil_wire::scripts::NetworkGrant>,
    credentials: Vec<yggdrasil_wire::scripts::CredentialGrant>,
) -> Script {
    let mut s = script(code, network, credentials);
    s.language = Language::Python;
    s
}

/// Lo script fa le richieste `urls` e restituisce in `esito` lo stato o il
/// codice d'errore di ognuna; `credential` per ognuna, se c'è.
fn requests_py(reqs: &[(String, Option<&str>)]) -> String {
    let list: Vec<Value> = reqs
        .iter()
        .map(|(url, credential)| json!([url, credential]))
        .collect();
    format!(
        "import json\nREQS = json.loads({:?})\n\ndef main(vars):\n    out = []\n    for url, cred in REQS:\n        try:\n            r = http.request(url, credential=cred)\n            out.append(str(r.status))\n        except HttpError as e:\n            out.append(e.code)\n    return {{\"vars\": {{\"esito\": \",\".join(out)}}}}\n",
        Value::Array(list).to_string()
    )
}

// ------------------------------------------------------------ corse ----

#[tokio::test]
async fn python_step_runs_with_python_init() {
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = py(
        "def main(vars):\n    log.info(\"ciao\")\n    return {\"vars\": {\"esito\": \"n\" + str(len(vars[\"caller.number\"]))}}\n",
        Vec::new(),
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    assert_eq!(esito(&outcome), "n10");
    let record = outcome.unwrap().record;
    assert_eq!(record.language, Language::Python);
    assert_eq!(record.logs.len(), 1);
    assert_eq!(record.logs[0].text, "ciao");
    let stored = serde_json::to_value(&record).unwrap();
    assert_eq!(stored["language"], "python");
}

#[tokio::test]
async fn python_host_not_granted() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = py(
        &requests_py(&[
            (format!("http://other.test:{port_no}/ok"), None),
            (format!("http://svc.test:{port_no}/ok"), None),
        ]),
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    assert_eq!(esito(&outcome), "not_granted,200");
    assert_eq!(seen.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn python_credential_to_its_host() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = py(
        &requests_py(&[
            (format!("http://other.test:{port_no}/seen"), Some("crm")),
            (
                format!("http://svc.test:{port_no}/seen"),
                Some("sconosciuta"),
            ),
            (format!("http://svc.test:{port_no}/seen"), Some("crm")),
        ]),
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
    assert_eq!(esito(&outcome), "not_granted,not_granted,200");
    assert_eq!(*seen.auth.lock().unwrap(), vec![format!("Bearer {SECRET}")]);
}

/// Una credenziale `basic` (utente e valore), oltre a quelle di
/// [`MemSecrets`].
const BASIC_ID: &str = "6760a1b2c3d4e5f607182934";
const BASIC_USER: &str = "utente";
const BASIC_SECRET: &str = "BASIC-SEGRETO-5e8a10";

struct PySecrets;

impl SecretPort for PySecrets {
    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<SecretValue, ()>> {
        Box::pin(async move {
            if id == BASIC_ID {
                return Ok(SecretValue {
                    kind: SecretKind::Basic,
                    username: Some(BASIC_USER.to_string()),
                    value: Zeroizing::new(BASIC_SECRET.to_string()),
                });
            }
            MemSecrets.resolve(id).await
        })
    }
}

/// Review Focus 7: ogni forma dell'eco provata in JavaScript (in chiaro nel
/// corpo e nelle intestazioni, base64 di `basic`, JSON alla PHP con
/// `\uXXXX` minuscolo e maiuscolo, JSON di serde, percent-encoding) arriva
/// mascherata allo script Python; registro, log e `vars` senza i valori.
#[tokio::test]
async fn python_echo_is_masked() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let base = format!("http://svc.test:{port_no}");
    let code = format!(
        r##"def main(vars):
    r = http.request("{base}/echo", credential="crm")
    k = http.request("{base}/echo", credential="key")
    b = http.request("{base}/echo", credential="bas")
    f = http.request("{base}/echo-forms", credential="odd")
    log.info(r.body + " " + k.body + " " + b.body + " " + f.body)
    return {{"vars": {{
        "corpo": r.body + "#" + k.body + "#" + b.body,
        "eco": r.headers["x-echo"] + "#" + k.headers["x-echo"] + "#" + b.headers["x-echo"],
        "forme": f.body,
        "forme_eco": f.headers["x-echo"],
    }}}}
"##
    );
    let s = py(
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
            credential("bas", BASIC_ID, CredentialMode::Basic, &["svc.test"]),
            credential(
                "odd",
                ODD_SECRET_ID,
                CredentialMode::Query {
                    param: "k".to_string(),
                },
                &["svc.test"],
            ),
        ],
    );
    let p = port_with(&shared, &s, Arc::new(PySecrets));
    let outcome = run(&p, &s, &["corpo", "eco", "forme", "forme_eco"], STEP)
        .await
        .unwrap();
    assert_eq!(outcome.vars["corpo"], "Bearer ***|#|***#Basic ***|");
    assert_eq!(outcome.vars["eco"], "Bearer ***|#|***#Basic ***|");
    assert_eq!(outcome.vars["forme"], "***|***|***|k=***");
    assert_eq!(outcome.vars["forme_eco"], "***");
    let basic = STANDARD.encode(format!("{BASIC_USER}:{BASIC_SECRET}"));
    let record = serde_json::to_string(&outcome.record).unwrap();
    let forms = [
        SECRET.to_string(),
        OTHER_SECRET.to_string(),
        BASIC_SECRET.to_string(),
        basic,
        ODD_SECRET.to_string(),
        php_json(ODD_SECRET, false),
        php_json(ODD_SECRET, true),
        "ab/cd".to_string(),
        "ab\\/cd".to_string(),
        "ab%2Fcd".to_string(),
    ];
    let vars: Vec<&String> = outcome.vars.values().collect();
    for text in vars.into_iter().chain(std::iter::once(&record)) {
        for form in &forms {
            assert!(!text.contains(form.as_str()), "{form} in {text}");
        }
    }
    assert!(record.contains("***"));
    assert_eq!(outcome.record.logs.len(), 1);
    assert_eq!(outcome.record.http.len(), 4);
}

#[tokio::test]
async fn python_too_large() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = py(
        &requests_py(&[(format!("http://svc.test:{port_no}/big"), None)]),
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let outcome = run(&port(&shared, &s), &s, &["esito"], STEP).await;
    assert_eq!(esito(&outcome), "too_large");
    let http = &outcome.unwrap().record.http;
    assert_eq!(http[0].error.as_deref(), Some("too_large"));
}

#[tokio::test]
async fn python_slow_response_timeout() {
    let port_no = serve(Seen::default()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = py(
        &format!(
            "def main(vars):\n    http.request(\"http://svc.test:{port_no}/slow\")\n    return {{\"vars\": {{\"esito\": \"arrivato\"}}}}\n"
        ),
        vec![grant("svc.test", Scheme::Http, Some(port_no))],
        Vec::new(),
    );
    let p = Arc::new(port(&shared, &s));
    let started = Instant::now();
    let task = {
        let (p, s) = (p.clone(), s.clone());
        tokio::spawn(async move { run(&p, &s, &["esito"], Duration::from_secs(1)).await })
    };
    let pgid = one_muspell_group().await;
    let failure = task.await.unwrap().unwrap_err();
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(failure.code, StepErrorCode::Timeout);
    assert_eq!(failure.record.language, Language::Python);
    assert_eq!(failure.record.http.len(), 1, "{:?}", failure.record.http);
    assert_eq!(failure.record.http[0].error.as_deref(), Some("timeout"));
    assert_group_gone(pgid).await;
}

#[tokio::test]
async fn python_infinite_loop_is_timeout() {
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = py(
        "def main(vars):\n    while True:\n        pass\n",
        Vec::new(),
        Vec::new(),
    );
    let p = Arc::new(port(&shared, &s));
    let started = Instant::now();
    let task = {
        let (p, s) = (p.clone(), s.clone());
        tokio::spawn(async move { run(&p, &s, &[], Duration::from_secs(1)).await })
    };
    let pgid = one_muspell_group().await;
    let failure = task.await.unwrap().unwrap_err();
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(failure.code, StepErrorCode::Timeout);
    assert_eq!(failure.record.error.unwrap().kind, "timeout");
    assert_group_gone(pgid).await;
    assert!(wait_for(|| muspell_groups().is_empty(), Duration::from_secs(1)).await);
}

// ------------------------------------------------- SIGABRT (P10) ----

/// Percorso vero: la lista cresce con `realloc` fino al tetto di 64 MiB.
#[tokio::test]
async fn python_sigabrt_memory_maps_to_memory() {
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = py(
        "def main(vars):\n    a = []\n    while True:\n        a.append(0)\n",
        Vec::new(),
        Vec::new(),
    );
    let failure = run(&port(&shared, &s), &s, &[], STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Memory, "{:?}", failure.record);
    assert_eq!(failure.record.error.unwrap().kind, "memory");

    // Finto `muspell`: SIGABRT con il testo dell'allocatore di Rust.
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{}\necho 'memory allocation of 67108864 bytes failed' >&2\nkill -s ABRT $$",
        ready_frame()
    );
    let (_data, _bin, fake) = fake_shared(&body).await;
    let failure = run(&port(&fake, &s), &s, &[], STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Memory);
    let error = failure.record.error.unwrap();
    assert_eq!(error.kind, "memory");
    assert_eq!(error.message, None);

    // Un avviso scritto prima dell'abort non cambia l'esito.
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{}\necho 'script:3: DeprecationWarning: utcnow' >&2\necho 'memory allocation of 8 bytes failed' >&2\nkill -s ABRT $$",
        ready_frame()
    );
    let (_data, _bin, fake) = fake_shared(&body).await;
    let failure = run(&port(&fake, &s), &s, &[], STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Memory);

    // SIGABRT senza il testo: un crash qualunque, `script`.
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{}\necho 'altro guasto' >&2\nkill -s ABRT $$",
        ready_frame()
    );
    let (_data, _bin, fake) = fake_shared(&body).await;
    let failure = run(&port(&fake, &s), &s, &[], STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Script);
    assert_eq!(failure.record.error.unwrap().kind, "crash");

    // Il testo senza SIGABRT (uscita normale): `script`.
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{}\necho 'memory allocation of 8 bytes failed' >&2\nexit 1",
        ready_frame()
    );
    let (_data, _bin, fake) = fake_shared(&body).await;
    let failure = run(&port(&fake, &s), &s, &[], STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Script);
    assert_eq!(failure.record.error.unwrap().kind, "crash");
}

#[tokio::test]
async fn javascript_sigabrt_stays_script() {
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{}\necho 'memory allocation of 67108864 bytes failed' >&2\nkill -s ABRT $$",
        ready_frame()
    );
    let (_data, _bin, fake) = fake_shared(&body).await;
    let s = script("function main(vars) {}", Vec::new(), Vec::new());
    let failure = run(&port(&fake, &s), &s, &[], STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Script);
    assert_eq!(failure.record.error.unwrap().kind, "crash");
}

/// Il finto `muspell` riceve `init` con il linguaggio dello script (lo
/// stdin passa a `cat` dal descrittore 3, come in `script_port`: dash dà
/// `/dev/null` a un comando in background).
#[tokio::test]
async fn init_carries_the_script_language() {
    let out_dir = tempfile::tempdir().unwrap();
    let out = out_dir.path().join("init.bin");
    let result = printf_frame(&json!({ "t": "result", "vars": {}, "destination": null }));
    let body = format!(
        "exec 3<&0\n/usr/bin/cat > '{out}' <&3 2>/dev/null &\n{}\ni=0\nuntil /usr/bin/grep -qa language '{out}' || [ $i -ge 100 ]; do /usr/bin/sleep 0.05; i=$((i+1)); done\n{result}",
        ready_frame(),
        out = out.display(),
    );
    let (_data, _bin, fake) = fake_shared(&body).await;
    for (s, name) in [
        (
            py("def main(vars):\n    pass\n", Vec::new(), Vec::new()),
            "python",
        ),
        (
            script("function main(vars) {}", Vec::new(), Vec::new()),
            "javascript",
        ),
    ] {
        let _ = std::fs::remove_file(&out);
        let outcome = run(&port(&fake, &s), &s, &[], STEP).await;
        assert!(outcome.is_ok(), "{outcome:?}");
        // La prima cornice scritta dal server è `init`.
        let bytes = std::fs::read(&out).unwrap();
        let len = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
        let init: Value = serde_json::from_slice(&bytes[4..4 + len]).unwrap();
        assert_eq!(init["t"], "init");
        assert_eq!(init["language"], name, "{init}");
    }
}

// ----------------------------------------------------- limitatore ----

#[tokio::test]
async fn mixed_languages_share_limiter() {
    let seen = Seen::default();
    let port_no = serve(seen.clone()).await;
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let network = vec![grant("svc.test", Scheme::Http, Some(port_no))];
    let js = script(
        &format!(
            r#"function main(vars) {{
  http.request({{ url: "http://svc.test:{port_no}/hold" }});
}}"#
        ),
        network.clone(),
        Vec::new(),
    );
    let python = py(
        &format!("def main(vars):\n    http.request(\"http://svc.test:{port_no}/hold\")\n"),
        network,
        Vec::new(),
    );
    let p_js = Arc::new(port(&shared, &js));
    let p_py = Arc::new(port(&shared, &python));
    let tasks: Vec<_> = (0..9)
        .map(|i| {
            let (p, s) = if i % 2 == 0 {
                (p_py.clone(), python.clone())
            } else {
                (p_js.clone(), js.clone())
            };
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
        let outcome = task.await.unwrap();
        assert!(outcome.is_ok(), "{outcome:?}");
    }
}

// -------------------------------------------------------- servizio ----

async fn python_sx() -> Sx {
    sfx(true).await
}

#[tokio::test]
async fn create_python_script() {
    let sx = python_sx().await;
    let created = sx
        .create(
            input(json!({"name": "py_crm", "language": "python", "code": PY_CODE})),
            false,
        )
        .await
        .unwrap();
    assert_eq!(created.language, Language::Python);
    assert!(created.problems.is_empty(), "{:?}", created.problems);
    let listed = scripts::list(&sx.state, sx.tenant(), page(), None)
        .await
        .unwrap();
    assert_eq!(listed.items[0].language, Language::Python);
    let entries = audit::list(&sx.tenant().db).await.unwrap();
    let subjects: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.action == "script.create")
        .map(|entry| entry.subject.as_str())
        .collect();
    assert_eq!(subjects, vec!["py_crm (python)"]);

    // v1: 201 con `language: "python"` nel dettaglio e nell'elenco.
    let env = env(true).await;
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts",
            Some(json!({"name": "py_crm", "language": "python", "code": PY_CODE})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["language"], "python");
    assert_eq!(reply.body["problems"], json!([]));
    let reply = env.call("GET", "/api/v1/scripts", None).await;
    assert_eq!(
        reply.body["items"][0]["language"], "python",
        "{}",
        reply.body
    );
}

fn page() -> yggdrasil_server::services::page::PageRequest {
    yggdrasil_server::services::page::PageRequest {
        limit: 50,
        after: None,
    }
}

fn invalid(error: ServiceError) -> (&'static str, String) {
    match error {
        ServiceError::Invalid { field, message } => (field, message),
        other => panic!("atteso Invalid, trovato {other:?}"),
    }
}

#[tokio::test]
async fn unknown_language_is_422() {
    for value in [json!("ruby"), json!("Python"), json!(null), json!(1)] {
        let error = scripts::parse_input(json!({"name": "x", "language": value, "code": PY_CODE}))
            .unwrap_err();
        assert_eq!(invalid(error).0, "language", "{value}");
    }
    let env = env(true).await;
    for (uri, body) in [
        (
            "/api/v1/scripts",
            json!({"name": "rb", "language": "ruby", "code": PY_CODE}),
        ),
        (
            "/api/v1/scripts/check",
            json!({"language": "ruby", "code": PY_CODE}),
        ),
    ] {
        let reply = env.call("POST", uri, Some(body)).await;
        assert_eq!(
            reply.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{uri}: {}",
            reply.body
        );
        assert_eq!(reply.field(), Some("language"), "{uri}: {}", reply.body);
    }
}

#[tokio::test]
async fn patch_language_is_422() {
    for value in [json!("javascript"), json!("python"), json!("ruby")] {
        let (field, message) =
            invalid(scripts::parse_patch(json!({"language": value, "code": PY_CODE})).unwrap_err());
        assert_eq!(field, "language");
        assert_eq!(message, IMMUTABLE);
    }
    let env = env(true).await;
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts",
            Some(json!({"name": "py_crm", "language": "python", "code": PY_CODE})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let id = reply.body["id"].as_str().unwrap().to_string();
    let reply = env
        .call(
            "PATCH",
            &format!("/api/v1/scripts/{id}"),
            Some(json!({"language": "javascript"})),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("language"));
    assert_eq!(reply.body["error"]["message"], IMMUTABLE);
    // Il linguaggio resta quello della creazione anche cambiando il codice.
    let reply = env
        .call(
            "PATCH",
            &format!("/api/v1/scripts/{id}"),
            Some(json!({"code": format!("# due\n{PY_CODE}")})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["language"], "python");
    assert_eq!(reply.body["revision"], 2);
}

fn syntax_message(message: &str) {
    assert!(
        message.starts_with("riga ")
            && message.contains(", colonna ")
            && message.ends_with(": errore di sintassi."),
        "{message}"
    );
}

#[tokio::test]
async fn check_python_ok_and_syntax_error() {
    let sx = python_sx().await;
    scripts::check(&sx.state, sx.tenant(), Language::Python, PY_CODE)
        .await
        .unwrap();
    // `check` non esegue: un livello superiore che lancerebbe resta valido.
    scripts::check(
        &sx.state,
        sx.tenant(),
        Language::Python,
        "raise RuntimeError(\"mai eseguito\")\n",
    )
    .await
    .unwrap();
    let bad = "def main(vars):\n    return (\n";
    let (field, message) = invalid(
        scripts::check(&sx.state, sx.tenant(), Language::Python, bad)
            .await
            .unwrap_err(),
    );
    assert_eq!(field, "code");
    syntax_message(&message);
    // Codice JavaScript dichiarato Python: errore di sintassi, anche nel
    // salvataggio; lo stesso codice come JavaScript passa.
    let (field, message) = invalid(
        scripts::check(&sx.state, sx.tenant(), Language::Python, JS_CODE)
            .await
            .unwrap_err(),
    );
    assert_eq!(field, "code");
    syntax_message(&message);
    let error = sx
        .create(
            input(json!({"name": "misto", "language": "python", "code": JS_CODE})),
            false,
        )
        .await
        .unwrap_err();
    assert_eq!(invalid(error).0, "code");
    scripts::check(&sx.state, sx.tenant(), Language::Javascript, JS_CODE)
        .await
        .unwrap();
    // E il contrario: Python dichiarato JavaScript.
    assert_eq!(
        invalid(
            scripts::check(&sx.state, sx.tenant(), Language::Javascript, PY_CODE)
                .await
                .unwrap_err()
        )
        .0,
        "code"
    );
    // Anche la modifica verifica nel linguaggio dello script.
    let created = sx
        .create(
            input(json!({"name": "py_ok", "language": "python", "code": PY_CODE})),
            false,
        )
        .await
        .unwrap();
    let error = scripts::update(
        &sx.state,
        sx.tenant(),
        &sx.admin,
        &created.id,
        serde_json::from_value(json!({"code": JS_CODE})).unwrap(),
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(invalid(error).0, "code");

    // v1: 200, poi 422 con la riga e la colonna.
    let env = env(true).await;
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts/check",
            Some(json!({"language": "python", "code": PY_CODE})),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = env
        .call(
            "POST",
            "/api/v1/scripts/check",
            Some(json!({"language": "python", "code": bad})),
        )
        .await;
    assert_eq!(
        reply.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        reply.body
    );
    assert_eq!(reply.field(), Some("code"));
    syntax_message(reply.body["error"]["message"].as_str().unwrap());
}

/// Review Focus 6: l'approvazione di uno script JavaScript non vale per
/// uno script Python con lo stesso codice e la stessa richiesta.
#[tokio::test]
async fn approval_not_shared_across_scripts_with_same_code() {
    let sx = python_sx().await;
    // Valido nei due linguaggi.
    let code = "x = 1\n";
    let body = |name: &str, language: &str| {
        json!({"name": name, "language": language, "code": code, "exec": [
            {"name": "prog", "path": "/usr/bin/echo",
             "args": [{"literal": "--varco"}], "reason": "apre il varco"}
        ]})
    };
    let js = sx
        .create(input(body("apri_js", "javascript")), false)
        .await
        .unwrap();
    assert!(js.problems.is_empty(), "{:?}", js.problems);
    let records = control_records(&sx, &js.id).await;
    assert_eq!(records.len(), 1);
    decide(&sx, &records[0], ApprovalStatus::Approved, Some("va bene")).await;
    let js = scripts::get(&sx.state, sx.tenant(), &js.id).await.unwrap();
    assert_eq!(js.exec[0].status, GrantStatus::Approved);

    let python = sx
        .create(input(body("apri_py", "python")), false)
        .await
        .unwrap();
    assert!(python.problems.is_empty(), "{:?}", python.problems);
    assert_eq!(python.code_sha256, js.code_sha256);
    assert_eq!(python.exec[0].status, GrantStatus::Pending);
    let records = control_records(&sx, &python.id).await;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].status, ApprovalStatus::Pending);
    // L'approvazione dello script JavaScript resta sua.
    let js = scripts::get(&sx.state, sx.tenant(), &js.id).await.unwrap();
    assert_eq!(js.exec[0].status, GrantStatus::Approved);
}

#[tokio::test]
async fn sandbox_view_lists_python_modules() {
    let sx = python_sx().await;
    let view = scripts::sandbox(&sx.state);
    let modules: Vec<&str> = view
        .limits
        .python_modules
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(modules, PYTHON_MODULES);
    assert_eq!(view.limits.python_version, PYTHON_VERSION);
    assert_eq!(view.limits.python_version, "3.14 (RustPython 0.6.0)");
    let env = env(false).await;
    let reply = env.call("GET", "/api/v1/scripts/sandbox", None).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        reply.body["limits"]["python_modules"],
        json!(PYTHON_MODULES)
    );
    assert_eq!(
        reply.body["limits"]["python_version"],
        "3.14 (RustPython 0.6.0)"
    );
}

// --------------------------------------------------------- OpenAPI ----

#[test]
fn openapi_script_language_enum() {
    let document = serde_json::to_value(openapi()).unwrap();
    let schemas = &document["components"]["schemas"];
    let resolve = |property: &Value| -> Value {
        let mut value = property.clone();
        // `oneOf` con `null` per un campo facoltativo.
        if let Some(options) = value.get("oneOf").and_then(Value::as_array) {
            value = options
                .iter()
                .find(|option| option.get("type") != Some(&json!("null")))
                .cloned()
                .unwrap();
        }
        if let Some(reference) = value.get("$ref").and_then(Value::as_str) {
            let name = reference.rsplit('/').next().unwrap();
            value = schemas[name].clone();
        }
        value
    };
    for schema in [
        "ScriptBody",
        "ScriptDetailBody",
        "NewScriptBody",
        "ScriptCheckBody",
    ] {
        let property = &schemas[schema]["properties"]["language"];
        assert!(property.is_object(), "{schema}");
        let resolved = resolve(property);
        assert_eq!(
            resolved["enum"],
            json!(["javascript", "python"]),
            "{schema}: {property}"
        );
    }
    // Il dettaglio di un'approvazione porta il linguaggio, `null` se il
    // codice non è più quello della richiesta.
    let detail = &schemas["ApprovalDetailBody"]["properties"]["language"];
    assert_eq!(
        resolve(detail)["enum"],
        json!(["javascript", "python"]),
        "{detail}"
    );
    // `PATCH` non ha `language`.
    assert!(schemas["ScriptPatchBody"]["properties"]["language"].is_null());
    let tags = document["tags"].as_array().unwrap();
    let text = tags.iter().find(|tag| tag["name"] == "scripts").unwrap()["description"]
        .as_str()
        .unwrap();
    for needle in [
        "Python",
        "def main(vars)",
        "HttpError",
        "ExecError",
        "import",
        PYTHON_VERSION,
        IMMUTABLE,
    ] {
        assert!(text.contains(needle), "{needle}");
    }
    assert!(!text.contains("{python_version}"), "{text}");
    for module in PYTHON_MODULES {
        assert!(text.contains(&format!("`{module}`")), "{module}");
    }
}

// ------------------------------------------------ stderr e variabili ----

const VAR_MARK: &str = "VARIABILE-DELLA-CHIAMATA-7c1e93";

/// Lo stderr di `muspell` dopo un fallimento: nel log solo la misura, mai
/// il testo (lo script ci può scrivere le variabili della chiamata).
async fn assert_stderr_not_logged(
    port: &yggdrasil_server::flows::script_port::ServerScripts,
    s: &Script,
    logs: &crate::config_v1::LogCapture,
) -> usize {
    let request = ScriptRun {
        script_id: s.id.to_hex(),
        vars: [("caller.number".to_string(), VAR_MARK.to_string())].into(),
        outputs: Vec::new(),
        destinations: Vec::new(),
        origin: yggdrasil_heimdall::ports::ScriptOrigin::Actuator {
            name: "a1".to_string(),
            run_id: "6760a1b2c3d4e5f607182930".to_string(),
        },
    };
    let failure = port.run(request, STEP).await.unwrap_err();
    assert_eq!(failure.code, StepErrorCode::Script, "{:?}", failure.record);
    assert!(
        !serde_json::to_string(&failure.record)
            .unwrap()
            .contains(VAR_MARK)
    );
    let id = s.id.to_hex();
    let text = logs.text();
    assert!(!text.contains(VAR_MARK), "variabile nel log:\n{text}");
    let line = text
        .lines()
        .find(|line| line.contains("stderr di muspell") && line.contains(&id))
        .unwrap_or_else(|| panic!("nessuna riga dello stderr per {id}:\n{text}"));
    let bytes: usize = line
        .split("stderr_bytes=")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("misura assente: {line}"));
    bytes
}

/// §26.1 «Log»: uno script Python che scrive una variabile su stderr
/// (eccezione in `__del__`, stampata da `sys.unraisablehook`) e poi
/// fallisce non la porta nel log del server, nemmeno a `trace`.
#[tokio::test]
async fn python_stderr_with_vars_never_logged() {
    let logs = crate::config_v1::capture_logs();
    let data = data_dir();
    let shared = probed(muspell(), data.path()).await;
    let s = py(
        "class Eco:\n    def __init__(self, v):\n        self.v = v\n    def __del__(self):\n        raise RuntimeError(self.v)\n\ndef main(vars):\n    e = Eco(vars[\"caller.number\"])\n    del e\n    raise ValueError(\"fine\")\n",
        Vec::new(),
        Vec::new(),
    );
    let bytes = assert_stderr_not_logged(&port(&shared, &s), &s, &logs).await;
    assert!(bytes > 0, "lo script non ha scritto su stderr");
}

/// Lo stesso con un finto `muspell` che scrive la variabile su stderr ed
/// esce senza esito, per JavaScript e per Python.
#[tokio::test]
async fn stderr_with_vars_never_logged_any_language() {
    let logs = crate::config_v1::capture_logs();
    let body = format!(
        "/usr/bin/head -c 4 >/dev/null\n{}\necho 'avviso: {VAR_MARK}' >&2\nexit 1",
        ready_frame()
    );
    let (_data, _bin, fake) = fake_shared(&body).await;
    for s in [
        script("function main(vars) {}", Vec::new(), Vec::new()),
        py("def main(vars):\n    pass\n", Vec::new(), Vec::new()),
    ] {
        let bytes = assert_stderr_not_logged(&port(&fake, &s), &s, &logs).await;
        assert_eq!(bytes, "avviso: ".len() + VAR_MARK.len() + 1);
    }
}
