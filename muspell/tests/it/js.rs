//! Runtime JavaScript e API dello script (spec degli script, §11, §12): binario
//! vero, il test fa da server.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use yggdrasil_sandbox::proto::{
    ChildMsg, ErrorKind, ExecResponse, HttpResponse, Init, LogLevel, Mode, ReplyError, ServerMsg,
};

use crate::{assert_ready, init, run_init, show, spawn};

fn run_with(code: &str, tweak: impl FnOnce(&mut Init)) -> Vec<ChildMsg> {
    let mut init = init(Mode::Run, code);
    tweak(&mut init);
    let (msgs, exit) = run_init(init);
    assert_eq!(
        (exit.code, exit.signal),
        (Some(0), None),
        "{exit:?} {}",
        show(&msgs)
    );
    assert_ready(msgs.first());
    msgs
}

/// Corsa con gli `outputs` dati; restituisce i messaggi dopo `ready`.
fn run(code: &str, outputs: &[&str]) -> Vec<ChildMsg> {
    let mut msgs = run_with(code, |init| {
        init.outputs = outputs.iter().map(|s| (*s).to_owned()).collect();
    });
    msgs.remove(0);
    msgs
}

fn vars(msgs: &[ChildMsg]) -> BTreeMap<String, String> {
    match msgs.last() {
        Some(ChildMsg::Result { vars, .. }) => vars.clone(),
        _ => panic!("atteso result: {}", show(msgs)),
    }
}

fn error(msgs: &[ChildMsg]) -> (ErrorKind, String, Option<u32>, Option<u32>) {
    match msgs.last() {
        Some(ChildMsg::Error {
            kind,
            message,
            line,
            column,
        }) => (*kind, message.clone(), *line, *column),
        _ => panic!("atteso error: {}", show(msgs)),
    }
}

#[test]
fn globals_absent() {
    let msgs = run(
        r#"function main() {
             const names = ["require", "process", "std", "os", "fetch", "setTimeout", "console"];
             return { vars: { t: names.map((n) => typeof globalThis[n]).join(",") } };
           }"#,
        &["t"],
    );
    assert_eq!(
        vars(&msgs)["t"],
        ["undefined"; 7].join(","),
        "{}",
        show(&msgs)
    );
}

#[test]
fn dynamic_import_rejected() {
    let msgs = run("function main() { return import('x'); }", &[]);
    assert_eq!(error(&msgs).0, ErrorKind::Exception, "{}", show(&msgs));
    let msgs = run(
        "async function main() { try { await import('/etc/passwd'); return { vars: { r: 'caricato' } }; } catch (e) { return { vars: { r: 'rifiutato' } }; } }",
        &["r"],
    );
    assert_eq!(vars(&msgs)["r"], "rifiutato", "{}", show(&msgs));
}

#[test]
fn static_import_is_syntax_error_in_check() {
    let (msgs, exit) = run_init(init(
        Mode::Check,
        "// riga 1\nimport x from \"y\";\nfunction main() {}\n",
    ));
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert_ready(msgs.first());
    let (kind, _, line, column) = error(&msgs);
    assert_eq!(kind, ErrorKind::Syntax, "{}", show(&msgs));
    assert_eq!(line, Some(2), "{}", show(&msgs));
    assert!(column.is_some_and(|c| c >= 1), "{}", show(&msgs));

    // Codice valido: `checked`, e niente esecuzione (nessun `log`).
    let (msgs, exit) = run_init(init(
        Mode::Check,
        "log.info('eseguito'); for (;;) {} function main() {}",
    ));
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert_eq!(msgs.len(), 2, "{}", show(&msgs));
    assert!(matches!(msgs[1], ChildMsg::Checked(_)), "{}", show(&msgs));

    // Lo stesso errore nel modo `run` è `syntax`, con la riga.
    let msgs = run("\n\nfunction main( {", &[]);
    let (kind, _, line, _) = error(&msgs);
    assert_eq!(
        (kind, line),
        (ErrorKind::Syntax, Some(3)),
        "{}",
        show(&msgs)
    );
}

#[test]
fn infinite_loop_interrupted() {
    let deadline_ms = 600;
    let mut init = init(
        Mode::Run,
        "function main() { for (;;) { try { for (;;) {} } catch (e) {} } }",
    );
    init.deadline_ms = deadline_ms;
    let started = Instant::now();
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init));
    let msgs = child.recv_all();
    let elapsed = started.elapsed();
    let exit = child.finish();
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert_eq!(error(&msgs).0, ErrorKind::Interrupted, "{}", show(&msgs));
    assert!(
        elapsed <= Duration::from_millis(deadline_ms + 200),
        "{elapsed:?}"
    );
}

/// Scadenza nei lavori in coda: `await` senza fine e ciclo dentro un `.then`.
#[test]
fn async_loops_interrupted() {
    let deadline_ms = 600;
    for code in [
        "async function main() { for (;;) await 0; }",
        "function main() { return Promise.resolve().then(() => { for (;;) {} }); }",
    ] {
        let mut init = init(Mode::Run, code);
        init.deadline_ms = deadline_ms;
        let started = Instant::now();
        let mut child = spawn(&["run"]);
        child.send(&ServerMsg::Init(init));
        let msgs = child.recv_all();
        let elapsed = started.elapsed();
        let exit = child.finish();
        assert_eq!(exit.code, Some(0), "{code}: {exit:?}");
        assert_eq!(
            error(&msgs).0,
            ErrorKind::Interrupted,
            "{code}: {}",
            show(&msgs)
        );
        assert!(
            elapsed <= Duration::from_millis(deadline_ms + 200),
            "{code}: {elapsed:?}"
        );
    }
}

#[test]
fn memory_limit() {
    for code in [
        "function main() { new Array(1e9).fill(1); }",
        // Stringhe vere (non concatenazioni pigre): 1 MiB in più a ogni giro.
        "function main() { const a = []; for (let i = 0; ; i++) a.push('x'.repeat((1 << 20) + i)); }",
    ] {
        let msgs = run(code, &[]);
        assert_eq!(error(&msgs).0, ErrorKind::Memory, "{code}: {}", show(&msgs));
    }
}

/// Il limite è quello di QuickJS (64 MiB), non `RLIMIT_AS` (256 MiB): 96
/// stringhe vere da 1 MiB tenute in vita superano il primo ma non il secondo,
/// 32 stanno sotto entrambi.
#[test]
fn memory_limit_is_the_64_mib_heap() {
    let code = |mib: u32| {
        format!(
            "function main() {{ const a = []; for (let i = 0; i < {mib}; i++) a.push('x'.repeat((1 << 20) + i)); return {{ vars: {{ n: a.length }} }}; }}"
        )
    };
    let msgs = run(&code(96), &["n"]);
    assert_eq!(error(&msgs).0, ErrorKind::Memory, "96 MiB: {}", show(&msgs));
    let msgs = run(&code(32), &["n"]);
    assert_eq!(vars(&msgs)["n"], "32", "32 MiB: {}", show(&msgs));
}

#[test]
fn deep_recursion_is_exception() {
    let msgs = run(
        "function f(n) { return f(n + 1) + 1; } function main() { f(0); }",
        &[],
    );
    let (kind, message, line, _) = error(&msgs);
    assert_eq!(kind, ErrorKind::Exception, "{}", show(&msgs));
    assert!(!message.is_empty() && message.chars().count() <= 512);
    assert_eq!(line, Some(1), "{}", show(&msgs));
}

#[test]
fn exception_has_message_and_line() {
    let msgs = run(
        "function main() {\n  const x = null;\n  return x.y;\n}",
        &[],
    );
    let (kind, message, line, column) = error(&msgs);
    assert_eq!(kind, ErrorKind::Exception, "{}", show(&msgs));
    assert!(message.contains("TypeError"), "{message}");
    assert_eq!(line, Some(3), "{}", show(&msgs));
    assert!(column.is_some(), "{}", show(&msgs));
    let long = "x".repeat(2000);
    let msgs = run(
        &format!("function main() {{ throw new Error('{long}'); }}"),
        &[],
    );
    assert_eq!(error(&msgs).1.chars().count(), 512);
}

#[test]
fn invalid_results() {
    let cases = [
        ("const nonMain = 1;", "main mancante"),
        (
            "function main() { return { vars: {}, altro: 1 }; }",
            "chiave sconosciuta",
        ),
        (
            "function main() { return { vars: { fuori: 'x' } }; }",
            "variabile fuori da outputs",
        ),
        (
            "function main() { return { vars: { a: 'x'.repeat(4097) } }; }",
            "valore oltre 4 KiB",
        ),
        (
            "function main() { return { destination: 'ignota' }; }",
            "destinazione non dichiarata",
        ),
        ("function main() { return 42; }", "non un oggetto"),
        (
            "function main() { return { vars: { a: undefined } }; }",
            "valore indefinito",
        ),
    ];
    for (code, what) in cases {
        let mut msgs = run_with(code, |init| {
            init.outputs = vec!["a".to_owned()];
            init.destinations = vec!["umano".to_owned()];
        });
        msgs.remove(0);
        assert_eq!(
            error(&msgs).0,
            ErrorKind::InvalidResult,
            "{what}: {}",
            show(&msgs)
        );
    }
    // Conversioni ammesse e destinazione dichiarata.
    let mut msgs = run_with(
        "function main() { return { vars: { s: 'a', n: 1.5, b: true, z: null, o: { k: [1, 2] } }, destination: 'umano' }; }",
        |init| {
            init.outputs = ["s", "n", "b", "z", "o"].map(str::to_owned).to_vec();
            init.destinations = vec!["umano".to_owned()];
        },
    );
    msgs.remove(0);
    assert_eq!(
        msgs.last(),
        Some(&ChildMsg::Result {
            vars: BTreeMap::from(
                [
                    ("s", "a"),
                    ("n", "1.5"),
                    ("b", "true"),
                    ("z", ""),
                    ("o", r#"{"k":[1,2]}"#),
                ]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
            ),
            destination: Some("umano".to_owned()),
        }),
        "{}",
        show(&msgs)
    );
    // `undefined` e `null`: nessun effetto.
    for code in ["function main() {}", "function main() { return null; }"] {
        let msgs = run(code, &[]);
        assert_eq!(
            msgs.last(),
            Some(&ChildMsg::Result {
                vars: BTreeMap::new(),
                destination: None
            }),
            "{code}"
        );
    }
}

#[test]
fn promise_from_main_resolved() {
    let msgs = run(
        "async function main() { await null; return { vars: { a: 'x' } }; }",
        &["a"],
    );
    assert_eq!(vars(&msgs)["a"], "x", "{}", show(&msgs));
    let msgs = run(
        "function main() { return new Promise((r) => Promise.resolve().then(() => r({ vars: { a: 'y' } }))); }",
        &["a"],
    );
    assert_eq!(vars(&msgs)["a"], "y", "{}", show(&msgs));
    let msgs = run(
        "async function main() { throw new Error('rifiutata'); }",
        &[],
    );
    let (kind, message, _, _) = error(&msgs);
    assert_eq!(kind, ErrorKind::Exception);
    assert!(message.contains("rifiutata"), "{message}");
    let msgs = run("function main() { return new Promise(() => {}); }", &[]);
    assert_eq!(error(&msgs).0, ErrorKind::InvalidResult, "{}", show(&msgs));
}

#[test]
fn vars_frozen() {
    let msgs = run(
        r#"function main(vars) {
             "use strict";
             let threw = "no";
             try { vars["caller.number"] = "x"; } catch (e) { threw = "si"; }
             try { vars.nuova = "x"; } catch (e) { threw += "si"; }
             return { vars: { f: String(Object.isFrozen(vars)), t: threw, n: vars["caller.number"] } };
           }"#,
        &["f", "t", "n"],
    );
    let v = vars(&msgs);
    assert_eq!(
        (v["f"].as_str(), v["t"].as_str(), v["n"].as_str()),
        ("true", "sisi", "0612345678")
    );
}

#[test]
fn log_51_lines_keeps_50_and_a_note() {
    let msgs = run(
        "function main() { log.warn('y'.repeat(600)); for (let i = 1; i < 51; i++) log.info('riga ' + i); }",
        &[],
    );
    let logs: Vec<(LogLevel, String)> = msgs
        .iter()
        .filter_map(|m| match m {
            ChildMsg::Log { level, text } => Some((*level, text.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(logs.len(), 51, "{}", show(&msgs));
    assert_eq!(logs[0], (LogLevel::Warn, "y".repeat(500)));
    assert_eq!(logs[1], (LogLevel::Info, "riga 1".to_owned()));
    assert_eq!(logs[49], (LogLevel::Info, "riga 49".to_owned()));
    assert_eq!(logs[50].0, LogLevel::Warn);
    assert!(logs[50].1.contains("50"), "{}", logs[50].1);
    assert!(matches!(msgs.last(), Some(ChildMsg::Result { .. })));
}

#[test]
fn http_roundtrip_through_frames() {
    let code = r#"function main(vars) {
      const r = http.request({
        method: "POST",
        url: "https://crm.example.com/clienti/" + vars["caller.number"],
        headers: { Accept: "application/json" },
        body: { n: 1 },
        credential: "crm",
        timeout_ms: 100000,
      });
      const c = r.json();
      let code = "";
      try {
        http.request({ url: "https://altro.example.com/" });
      } catch (e) {
        code = (e instanceof HttpError) + ":" + e.name + ":" + e.code;
      }
      return { vars: { status: String(r.status), moroso: c.moroso, h: r.headers["x-prova"], code } };
    }"#;
    let mut init = init(Mode::Run, code);
    init.outputs = ["status", "moroso", "h", "code"]
        .map(str::to_owned)
        .to_vec();
    init.http_grants = vec!["crm".to_owned()];
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init));
    assert_ready(child.recv().as_ref());

    let first = child.recv();
    let Some(ChildMsg::Http {
        id,
        method,
        url,
        headers,
        body,
        credential,
        timeout_ms,
    }) = first
    else {
        panic!("atteso http");
    };
    assert_eq!(method, "POST");
    assert_eq!(url, "https://crm.example.com/clienti/0612345678");
    assert!(headers.contains(&("Accept".to_owned(), "application/json".to_owned())));
    assert!(
        headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v == "application/json"),
        "{headers:?}"
    );
    assert_eq!(body.as_deref(), Some(r#"{"n":1}"#));
    assert_eq!(credential.as_deref(), Some("crm"));
    assert!(timeout_ms > 0 && timeout_ms <= 4900, "{timeout_ms}");
    child.send(&ServerMsg::HttpReply {
        id,
        ok: Some(HttpResponse {
            status: 404,
            headers: vec![("X-Prova".to_owned(), "uno".to_owned())],
            body: r#"{"moroso":"si"}"#.to_owned(),
        }),
        err: None,
    });

    let Some(ChildMsg::Http {
        id: second_id,
        method,
        credential,
        ..
    }) = child.recv()
    else {
        panic!("atteso il secondo http");
    };
    assert_ne!(second_id, id);
    assert_eq!(method, "GET");
    assert_eq!(credential, None);
    child.send(&ServerMsg::HttpReply {
        id: second_id,
        ok: None,
        err: Some(ReplyError {
            code: "not_granted".to_owned(),
        }),
    });
    let msgs = child.recv_all();
    let exit = child.finish();
    assert_eq!(exit.code, Some(0), "{exit:?}");
    let v = vars(&msgs);
    assert_eq!(v["status"], "404");
    assert_eq!(v["moroso"], "si");
    assert_eq!(v["h"], "uno");
    assert_eq!(v["code"], "true:HttpError:not_granted");
}

#[test]
fn exec_run_roundtrip_through_frames() {
    let code = r#"function main() {
      const r = exec.run("cancello", ["--varco", "12"], { stdin: "dati" });
      let code = "";
      try {
        exec.run("altro", []);
      } catch (e) {
        code = (e instanceof ExecError) + ":" + e.name + ":" + e.code;
      }
      return { vars: {
        r: JSON.stringify([r.exit, r.signal, r.stdout, r.stderr, r.timed_out, r.truncated]),
        keys: Object.keys(r).sort().join(","),
        frozen: String(Object.isFrozen(r)),
        code,
      } };
    }"#;
    let mut init = init(Mode::Run, code);
    init.outputs = ["r", "keys", "frozen", "code"].map(str::to_owned).to_vec();
    init.exec_grants = vec!["cancello".to_owned(), "altro".to_owned()];
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init));
    assert_ready(child.recv().as_ref());

    let Some(ChildMsg::Exec {
        id,
        grant,
        args,
        stdin,
    }) = child.recv()
    else {
        panic!("atteso exec");
    };
    assert_eq!(grant, "cancello");
    assert_eq!(args, ["--varco", "12"]);
    assert_eq!(stdin.as_deref(), Some("dati"));
    child.send(&ServerMsg::ExecReply {
        id,
        ok: Some(ExecResponse {
            exit: Some(0),
            signal: None,
            stdout: "ok\n".to_owned(),
            stderr: "attenzione\n".to_owned(),
            timed_out: false,
            truncated: true,
        }),
        err: None,
    });

    let Some(ChildMsg::Exec {
        id: second_id,
        grant,
        args,
        stdin,
    }) = child.recv()
    else {
        panic!("atteso il secondo exec");
    };
    assert_ne!(second_id, id);
    assert_eq!(grant, "altro");
    assert!(args.is_empty());
    assert_eq!(stdin, None);
    child.send(&ServerMsg::ExecReply {
        id: second_id,
        ok: None,
        err: Some(ReplyError {
            code: "pending".to_owned(),
        }),
    });
    let msgs = child.recv_all();
    let exit = child.finish();
    assert_eq!(exit.code, Some(0), "{exit:?}");
    let v = vars(&msgs);
    assert_eq!(v["r"], r#"[0,null,"ok\n","attenzione\n",false,true]"#);
    assert_eq!(v["keys"], "exit,signal,stderr,stdout,timed_out,truncated");
    assert_eq!(v["frozen"], "true");
    assert_eq!(v["code"], "true:ExecError:pending");
}

#[test]
fn exec_run_bad_args_is_args_error() {
    let msgs = run(
        r#"function main() {
             const calls = [
               () => exec.run("x", "a"),
               () => exec.run("x", [1]),
               () => exec.run("x", ["a", null]),
               () => exec.run(1, []),
               () => exec.run("x"),
               () => exec.run("x", [], { stdin: 3 }),
               () => exec.run("x", [], 5),
             ];
             const codes = calls.map((f) => {
               try { f(); return "eseguito"; } catch (e) { return (e instanceof ExecError) + ":" + e.code; }
             });
             return { vars: { c: codes.join(",") } };
           }"#,
        &["c"],
    );
    assert!(
        !msgs.iter().any(|m| matches!(m, ChildMsg::Exec { .. })),
        "{}",
        show(&msgs)
    );
    assert_eq!(vars(&msgs)["c"], ["true:args"; 7].join(","));
}

#[test]
fn exec_fourth_call_is_limit() {
    let code = r#"function main() {
      const codes = [];
      for (let i = 0; i < 4; i++) {
        try { exec.run("cancello", []); codes.push("eseguito"); } catch (e) { codes.push(e.code); }
      }
      return { vars: { c: codes.join(",") } };
    }"#;
    let mut init = init(Mode::Run, code);
    init.outputs = vec!["c".to_owned()];
    init.limits.max_exec = 3;
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init));
    assert_ready(child.recv().as_ref());
    for _ in 0..3 {
        let Some(ChildMsg::Exec { id, .. }) = child.recv() else {
            panic!("atteso exec");
        };
        child.send(&ServerMsg::ExecReply {
            id,
            ok: None,
            err: Some(ReplyError {
                code: "not_granted".to_owned(),
            }),
        });
    }
    let msgs = child.recv_all();
    let exit = child.finish();
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert!(
        !msgs.iter().any(|m| matches!(m, ChildMsg::Exec { .. })),
        "{}",
        show(&msgs)
    );
    assert_eq!(
        vars(&msgs)["c"],
        "not_granted,not_granted,not_granted,limit"
    );
}
