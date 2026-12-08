//! Processo figlio `yggdrasil render-template` (spec §8.2, Task 3): il
//! binario vero, senza MongoDB. Template ostili contenuti, ambiente vuoto,
//! al massimo quattro rendering insieme.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use yggdrasil_server::provisioning::ProvisioningShared;
use yggdrasil_server::provisioning::render::{RenderFailure, render_in_child};
use yggdrasil_telephony::provisioning::custom::{
    FileFormat, RenderRequest, TemplateError, TemplateMode,
};

const LIMITS: &str = "limiti di tempo o di memoria";

/// L'errore del template di un rendering non riuscito.
fn template(failure: RenderFailure) -> TemplateError {
    match failure {
        RenderFailure::Template(error) => error,
        RenderFailure::Busy => panic!("rendering occupato, atteso un errore del template"),
    }
}

fn binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_yggdrasil"))
}

fn shared() -> ProvisioningShared {
    ProvisioningShared {
        render_binary: Some(binary()),
        ..ProvisioningShared::default()
    }
}

fn request(source: &str) -> RenderRequest {
    RenderRequest {
        format: FileFormat::Cfg,
        mode: TemplateMode::Extra,
        source: source.into(),
        vars: serde_json::json!({
            "phone": {"mac": "805ec0aa1601", "model": "T54W", "label": ""},
            "lines": [{"line": 1, "number": "193", "display_name": "Luca",
                       "username": "193", "password": "s3cr3t-sip-pass", "transport": "udp"}],
            "firmware": null,
        }),
        generated: "#!version:1.0.0.1\naccount.1.enable = 1\n".into(),
    }
}

/// Lancia il binario a mano e restituisce (codice d'uscita, JSON di stdout).
fn run_child(input: &[u8]) -> (Option<i32>, serde_json::Value) {
    let mut child = Command::new(binary())
        .arg("render-template")
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(input);
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let json = serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null);
    (out.status.code(), json)
}

#[tokio::test]
async fn child_renders_and_returns_json() {
    let shared = shared();
    let text = render_in_child(&shared, &request("features.x = {{ lines[0].number }}\n"))
        .await
        .unwrap();
    assert_eq!(text, "features.x = 193\n");
    let text = render_in_child(&shared, &request("{{ generated }}"))
        .await
        .unwrap();
    assert_eq!(text, "#!version:1.0.0.1\naccount.1.enable = 1\n");

    // Errore del template: nel JSON, uscita 0.
    let err = template(
        render_in_child(&shared, &request("a = 1\nb = {{ phone.nope }}\n"))
            .await
            .unwrap_err(),
    );
    assert_eq!(err.line, Some(2), "{err:?}");
    assert!(!err.message.contains(LIMITS), "{err:?}");

    // Il protocollo del figlio, a mano.
    let input = serde_json::to_vec(&request("x = {{ phone.model }}")).unwrap();
    let (code, json) = run_child(&input);
    assert_eq!(code, Some(0));
    assert_eq!(json, serde_json::json!({"ok": "x = T54W"}));
    let input = serde_json::to_vec(&request("\n{{ nope }}")).unwrap();
    let (code, json) = run_child(&input);
    assert_eq!(code, Some(0));
    assert_eq!(json["error"]["line"], 2, "{json}");
    assert!(json["error"]["message"].is_string(), "{json}");
    // Ingresso non valido o oltre 4 MiB: errore nel JSON.
    let (code, json) = run_child(b"non json");
    assert_eq!(code, Some(0));
    assert!(json["error"]["message"].is_string(), "{json}");
    let (code, json) = run_child(&vec![b' '; 4 * 1024 * 1024 + 10]);
    assert_eq!(code, Some(0));
    assert!(json["error"]["message"].is_string(), "{json}");
}

#[tokio::test]
async fn hostile_templates_are_contained() {
    let shared = shared();
    let doubling = format!(
        "{{% set a = 'xxxxxxxxxxxxxxxx' %}}{}{{{{ a|length }}}}",
        "{% set a = a ~ a %}".repeat(40)
    );
    for source in [
        doubling.as_str(),
        "{% for i in range(100000) %}{% for j in range(100000) %}{% endfor %}{% endfor %}",
        "{% for i in range(100000) %}{{ i }}{% endfor %}",
        "{{ 'x' * 100000000 }}",
    ] {
        let start = Instant::now();
        let err = template(
            render_in_child(&shared, &request(source))
                .await
                .unwrap_err(),
        );
        assert!(start.elapsed() < Duration::from_secs(5), "{source}");
        assert!(err.message.contains(LIMITS), "{source}: {err:?}");
    }
    for source in [
        "{% include 'x' %}",
        "{{ debug() }}",
        "{% macro m() %}{% endmacro %}",
    ] {
        let err = template(
            render_in_child(&shared, &request(source))
                .await
                .unwrap_err(),
        );
        assert_eq!(err.line, Some(1), "{source}: {err:?}");
    }

    // Un figlio che non risponde viene ucciso dopo 3 secondi.
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("lento.sh");
    std::fs::write(&script, "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let slow = ProvisioningShared {
        render_binary: Some(script.clone()),
        ..ProvisioningShared::default()
    };
    let start = Instant::now();
    let err = template(render_in_child(&slow, &request("x")).await.unwrap_err());
    let elapsed = start.elapsed();
    assert!(elapsed >= Duration::from_millis(2900), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    assert!(err.message.contains(LIMITS), "{err:?}");

    // Uscita anomala (codice diverso da 0, nessun JSON).
    std::fs::write(&script, "#!/bin/sh\nexit 3\n").unwrap();
    let err = template(render_in_child(&slow, &request("x")).await.unwrap_err());
    assert!(err.message.contains(LIMITS), "{err:?}");
    // Morte per segnale.
    std::fs::write(&script, "#!/bin/sh\nkill -SEGV $$\n").unwrap();
    let err = template(render_in_child(&slow, &request("x")).await.unwrap_err());
    assert!(err.message.contains(LIMITS), "{err:?}");

    // Il servizio (qui il processo di test) è vivo e rende ancora.
    let text = render_in_child(&shared, &request("ok")).await.unwrap();
    assert_eq!(text, "ok");
}

#[tokio::test]
async fn child_not_started_is_busy_not_a_template_error() {
    let shared = ProvisioningShared {
        render_binary: Some(PathBuf::from("/nonexistent/yggdrasil-render")),
        ..ProvisioningShared::default()
    };
    let err = render_in_child(&shared, &request("x")).await.unwrap_err();
    assert_eq!(err, RenderFailure::Busy);
}

#[tokio::test]
async fn child_has_empty_environment() {
    let shared = shared();
    for source in ["{{ HOME }}", "{{ env }}", "{{ PATH }}", "{{ env.HOME }}"] {
        let err = template(
            render_in_child(&shared, &request(source))
                .await
                .unwrap_err(),
        );
        assert!(err.message.contains("non definit"), "{source}: {err:?}");
    }
}

#[tokio::test]
async fn concurrency_is_capped() {
    let shared = shared();
    // Quattro rendering in corso (i permessi tenuti qui): il quinto aspetta
    // 3 secondi, poi `RenderFailure::Busy`.
    let held = shared.renders.clone().acquire_many_owned(4).await.unwrap();
    let start = Instant::now();
    let err = render_in_child(&shared, &request("x")).await.unwrap_err();
    let elapsed = start.elapsed();
    // Un errore distinto, mai un errore del template (revisione finale, I3).
    assert_eq!(err, RenderFailure::Busy);
    assert!(elapsed >= Duration::from_millis(2900), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");

    // Liberato un permesso prima dei 3 secondi, il quinto passa.
    let mut held = held;
    let one = held.split(1).unwrap();
    let release = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        drop(one);
    });
    let text = render_in_child(&shared, &request("y")).await.unwrap();
    assert_eq!(text, "y");
    release.await.unwrap();
    drop(held);

    // Cinque rendering insieme: tutti finiscono, al massimo quattro alla volta.
    let mut tasks = Vec::new();
    for i in 0..5 {
        let shared = shared.clone();
        tasks.push(tokio::spawn(async move {
            render_in_child(&shared, &request(&format!("n = {i}"))).await
        }));
    }
    for (i, task) in tasks.into_iter().enumerate() {
        assert_eq!(task.await.unwrap().unwrap(), format!("n = {i}"));
    }
    assert_eq!(shared.renders.available_permits(), 4);
}
