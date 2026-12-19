//! Modo Python di `muspell` (Fase 5, pezzo 5): dipendenze, `Cargo.lock` e
//! libreria congelata (Task 1, P1, P2); interprete, isolamento e modi `run` e
//! `check` (Task 4); libreria `log`, `http`, `exec` (Task 5): binario vero, il
//! test fa da server.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use yggdrasil_sandbox::proto::{
    ChildMsg, ErrorKind, ExecResponse, HttpResponse, Init, Language, LogLevel, Mode, ReplyError,
    ServerMsg,
};

use crate::{Child, assert_ready, init, run_init, show, spawn};

/// `Cargo.lock` del workspace, letto alla compilazione del test.
const CARGO_LOCK: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.lock"));

/// Impronte della libreria congelata, rigenerate da `muspell/pylib/update.sh`.
const MANIFEST: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/pylib/MANIFEST"));

/// Sorgenti congelati della spec (§13.1) più il prelude di `muspell`.
const PYLIB_FILES: &[&str] = &[
    "abc.py",
    "base64.py",
    "collections/__init__.py",
    "_collections_abc.py",
    "datetime.py",
    "_pydatetime.py",
    "enum.py",
    "functools.py",
    "hashlib.py",
    "json/__init__.py",
    "json/decoder.py",
    "json/encoder.py",
    "json/scanner.py",
    "keyword.py",
    "linecache.py",
    "operator.py",
    "re/__init__.py",
    "re/_casefix.py",
    "re/_compiler.py",
    "re/_constants.py",
    "re/_parser.py",
    "reprlib.py",
    "string/__init__.py",
    "string/templatelib.py",
    "struct.py",
    "types.py",
    "_muspell_prelude.py",
];

/// Versioni (una per nome) dei pacchetti del `Cargo.lock` con quel nome.
fn locked_versions(name: &str) -> Vec<&'static str> {
    let mut versions = Vec::new();
    let mut lines = CARGO_LOCK.lines();
    while let Some(line) = lines.next() {
        if line == format!("name = \"{name}\"") {
            let version = lines
                .next()
                .and_then(|l| l.strip_prefix("version = \""))
                .and_then(|l| l.strip_suffix('"'))
                .expect("riga version dopo name");
            versions.push(version);
        }
    }
    versions
}

/// Nomi dei pacchetti del `Cargo.lock` che iniziano con `prefix`.
fn locked_names(prefix: &str) -> BTreeSet<&'static str> {
    CARGO_LOCK
        .lines()
        .filter_map(|l| l.strip_prefix("name = \""))
        .filter_map(|l| l.strip_suffix('"'))
        .filter(|n| n.starts_with(prefix))
        .collect()
}

#[test]
fn rustpython_lock_is_pinned() {
    let ruff = locked_names("rustpython-ruff_");
    assert_eq!(
        ruff,
        BTreeSet::from([
            "rustpython-ruff_python_ast",
            "rustpython-ruff_python_parser",
            "rustpython-ruff_python_trivia",
            "rustpython-ruff_source_file",
            "rustpython-ruff_text_size",
        ]),
    );
    for name in ruff {
        assert_eq!(locked_versions(name), ["0.16.5"], "{name}");
    }
    assert_eq!(
        locked_names("malachite"),
        BTreeSet::from([
            "malachite-base",
            "malachite-bigint",
            "malachite-nz",
            "malachite-q",
        ]),
    );
    for name in [
        "malachite-base",
        "malachite-bigint",
        "malachite-nz",
        "malachite-q",
    ] {
        assert_eq!(locked_versions(name), ["0.12.0"], "{name}");
    }
    assert_eq!(locked_versions("pymath"), ["0.2.0"]);
    for name in ["rustpython-vm", "rustpython-stdlib"] {
        assert_eq!(locked_versions(name), ["0.6.0"], "{name}");
    }
}

/// Ogni `.py` sotto `dir`, con il percorso relativo a `root`.
fn python_files(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).expect("lettura di pylib") {
        let path = entry.expect("voce di pylib").path();
        let rel = path
            .strip_prefix(root)
            .expect("sotto pylib")
            .to_str()
            .expect("percorso UTF-8")
            .to_owned();
        assert!(!rel.ends_with("__pycache__"), "cache in pylib: {rel}");
        if path.is_dir() {
            python_files(root, &path, out);
        } else if rel.ends_with(".py") {
            out.insert(rel);
        }
    }
}

#[test]
fn pylib_files_are_the_documented_ones() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("pylib");
    let expected: BTreeSet<String> = PYLIB_FILES.iter().map(|f| (*f).to_owned()).collect();

    let entries: Vec<(&str, &str)> = MANIFEST
        .lines()
        .map(|line| line.split_once("  ").expect("riga «sha256  percorso»"))
        .collect();
    let listed: Vec<&str> = entries.iter().map(|(_, path)| *path).collect();
    let mut sorted = listed.clone();
    sorted.sort_unstable();
    assert_eq!(listed, sorted, "MANIFEST ordinato per percorso");
    let listed: BTreeSet<String> = listed.iter().map(|p| (*p).to_owned()).collect();
    assert_eq!(listed, expected, "elenco del MANIFEST");

    for (hash, path) in &entries {
        let bytes = std::fs::read(root.join(path)).expect("file del MANIFEST");
        let actual: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(&actual, hash, "impronta di {path}");
    }

    let mut on_disk = BTreeSet::new();
    python_files(&root, &root, &mut on_disk);
    assert_eq!(on_disk, expected, "file .py in muspell/pylib");
}

// --- Interprete, isolamento e modi `run`/`check` (Task 4) -------------------

/// `init` Python del modo dato.
fn py_init(mode: Mode, code: &str) -> Init {
    let mut init = init(mode, code);
    init.language = Language::Python;
    init
}

/// Corsa Python con `tweak` su `init`: uscita 0 e `ready` per primo; restituisce
/// i messaggi dopo `ready`.
fn py_run_with(code: &str, tweak: impl FnOnce(&mut Init)) -> Vec<ChildMsg> {
    let mut init = py_init(Mode::Run, code);
    tweak(&mut init);
    let (mut msgs, exit) = run_init(init);
    assert_eq!(
        (exit.code, exit.signal),
        (Some(0), None),
        "{exit:?} {}",
        show(&msgs)
    );
    assert_ready(msgs.first());
    msgs.remove(0);
    msgs
}

/// Corsa Python con gli `outputs` dati.
fn py_run(code: &str, outputs: &[&str]) -> Vec<ChildMsg> {
    py_run_with(code, |init| {
        init.outputs = outputs.iter().map(|s| (*s).to_owned()).collect();
    })
}

fn result_vars(msgs: &[ChildMsg]) -> BTreeMap<String, String> {
    match msgs.last() {
        Some(ChildMsg::Result { vars, .. }) => vars.clone(),
        _ => panic!("atteso result: {}", show(msgs)),
    }
}

fn last_error(msgs: &[ChildMsg]) -> (ErrorKind, String, Option<u32>, Option<u32>) {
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

/// Riga di codice Python che raggiunge `sys` per introspezione (§13.3: non è
/// una barriera), attraverso i globali del cercatore dei moduli integrati.
pub(crate) const REACH_SYS: &str = "[c for c in ().__class__.__base__.__subclasses__() if c.__name__ == \"BuiltinImporter\"][0].find_spec.__func__.__globals__[\"sys\"]";

#[test]
fn python_trivial_run() {
    let msgs = py_run(
        "def main(v):\n    return {\"vars\": {\"a\": \"1\"}}\n",
        &["a"],
    );
    assert_eq!(
        result_vars(&msgs),
        BTreeMap::from([("a".to_owned(), "1".to_owned())]),
        "{}",
        show(&msgs)
    );
}

#[test]
fn python_ready_before_compilation() {
    for mode in [Mode::Run, Mode::Check] {
        let (msgs, exit) = run_init(py_init(mode, "def main(v):\n    return (\n"));
        assert_eq!((exit.code, exit.signal), (Some(0), None), "{exit:?}");
        assert_ready(msgs.first());
        assert_eq!(msgs.len(), 2, "{}", show(&msgs));
        assert_eq!(last_error(&msgs).0, ErrorKind::Syntax, "{}", show(&msgs));
    }
}

#[test]
fn python_check_never_executes_code() {
    let code = "http.request(\"https://x\")\nlog.info(\"eseguito\")\nwhile True:\n    pass\ndef main(v):\n    pass\n";
    let (msgs, exit) = run_init(py_init(Mode::Check, code));
    assert_eq!((exit.code, exit.signal), (Some(0), None), "{exit:?}");
    assert_ready(msgs.first());
    assert_eq!(msgs.len(), 2, "{}", show(&msgs));
    assert!(matches!(msgs[1], ChildMsg::Checked(_)), "{}", show(&msgs));
}

#[test]
fn python_syntax_error_line_column() {
    let code = "def main(v):\nreturn 1\n";
    let (msgs, exit) = run_init(py_init(Mode::Check, code));
    assert_eq!(exit.code, Some(0), "{exit:?}");
    let (kind, message, line, column) = last_error(&msgs);
    assert_eq!(kind, ErrorKind::Syntax, "{}", show(&msgs));
    assert!(message.starts_with("IndentationError"), "{message}");
    assert_eq!(line, Some(2), "{}", show(&msgs));
    assert!(column.is_some_and(|c| c >= 1), "{}", show(&msgs));

    // Lo stesso errore nel modo `run`; e un `SyntaxError` a riga 3.
    let msgs = py_run(code, &[]);
    assert_eq!(last_error(&msgs).2, Some(2), "{}", show(&msgs));
    let msgs = py_run("x = 1\n\ndef main(v) pass\n", &[]);
    let (kind, message, line, column) = last_error(&msgs);
    assert_eq!(
        (kind, line),
        (ErrorKind::Syntax, Some(3)),
        "{}",
        show(&msgs)
    );
    assert!(message.starts_with("SyntaxError"), "{message}");
    assert!(column.is_some_and(|c| c >= 1), "{}", show(&msgs));
}

#[test]
fn python_result_conversions() {
    let code = r#"
def main(v):
    return {"vars": {
        "t": True, "f": False, "n": None, "i": 42, "g": -10**20, "x": 1.0, "y": 1.5,
        "l": [1, "à"], "d": {"k": (1, 2)}, "s": "testo", "m": "x" * 4096,
    }, "destination": "amm"}
"#;
    let outputs = ["t", "f", "n", "i", "g", "x", "y", "l", "d", "s", "m"];
    let msgs = py_run_with(code, |init| {
        init.outputs = outputs.iter().map(|s| (*s).to_owned()).collect();
        init.destinations = vec!["amm".to_owned()];
    });
    let Some(ChildMsg::Result { vars, destination }) = msgs.last() else {
        panic!("atteso result: {}", show(&msgs));
    };
    assert_eq!(destination.as_deref(), Some("amm"));
    let expected = [
        ("t", "true"),
        ("f", "false"),
        ("n", ""),
        ("i", "42"),
        ("g", "-100000000000000000000"),
        ("x", "1.0"),
        ("y", "1.5"),
        ("l", "[1,\"à\"]"),
        ("d", "{\"k\":[1,2]}"),
        ("s", "testo"),
    ];
    for (name, value) in expected {
        assert_eq!(vars[name], value, "{name}");
    }
    assert_eq!(vars["m"].len(), 4096);

    // `None` e un `dict` vuoto: nessun effetto.
    for code in [
        "def main(v):\n    return None\n",
        "def main(v):\n    return {}\n",
    ] {
        let msgs = py_run(code, &["a"]);
        assert!(
            matches!(msgs.last(), Some(ChildMsg::Result { vars, destination: None }) if vars.is_empty()),
            "{code}: {}",
            show(&msgs)
        );
    }

    for value in [
        "{\"vars\": {\"a\": float(\"nan\")}}",
        "{\"vars\": {\"a\": float(\"inf\")}}",
        "{\"vars\": {\"a\": [float(\"nan\")]}}",
        "{\"vars\": {\"a\": object()}}",
        "{\"vars\": {\"a\": [object()]}}",
        "{\"vars\": {\"a\": b\"x\"}}",
        "{\"vars\": {\"b\": \"x\"}}",
        "{\"vars\": {1: \"x\"}}",
        "{\"vars\": {\"a\": \"x\" * 4097}}",
        "{\"vars\": {\"a\": \"à\" * 2049}}",
        "{\"vars\": 5}",
        "{\"altro\": 1}",
        "{\"destination\": \"ignota\"}",
        "{\"destination\": 5}",
        "5",
        "[]",
        "\"testo\"",
    ] {
        let code = format!("def main(v):\n    return {value}\n");
        let msgs = py_run(&code, &["a"]);
        assert_eq!(
            last_error(&msgs).0,
            ErrorKind::InvalidResult,
            "{value}: {}",
            show(&msgs)
        );
    }
}

#[test]
fn python_missing_main() {
    for code in ["x = 1\n", "main = 5\n"] {
        let msgs = py_run(code, &[]);
        let (kind, message, ..) = last_error(&msgs);
        assert_eq!(kind, ErrorKind::InvalidResult, "{}", show(&msgs));
        if code == "x = 1\n" {
            assert_eq!(message, "`main` non definita");
        }
    }
}

#[test]
fn python_async_main() {
    let msgs = py_run(
        "async def main(v):\n    return {\"vars\": {\"a\": \"ok\"}}\n",
        &["a"],
    );
    assert_eq!(result_vars(&msgs)["a"], "ok", "{}", show(&msgs));

    let code = "class Mai:\n    def __await__(self):\n        yield\n\nasync def main(v):\n    await Mai()\n    return None\n";
    let msgs = py_run(code, &[]);
    let (kind, message, ..) = last_error(&msgs);
    assert_eq!(kind, ErrorKind::InvalidResult, "{}", show(&msgs));
    assert_eq!(message, "`main` asincrona sospesa");

    // Un'eccezione dentro la coroutine è un'eccezione dello script.
    let msgs = py_run("async def main(v):\n    raise KeyError(\"k\")\n", &[]);
    let (kind, message, line, _) = last_error(&msgs);
    assert_eq!(
        (kind, line),
        (ErrorKind::Exception, Some(2)),
        "{}",
        show(&msgs)
    );
    assert!(message.starts_with("KeyError"), "{message}");
}

#[test]
fn python_vars_are_read_only() {
    let msgs = py_run(
        "def main(v):\n    return {\"vars\": {\"a\": v[\"caller.number\"], \"t\": type(v).__name__}}\n",
        &["a", "t"],
    );
    let vars = result_vars(&msgs);
    assert_eq!(vars["a"], "0612345678");
    assert_eq!(vars["t"], "mappingproxy");

    let msgs = py_run("def main(v):\n    v[\"x\"] = \"1\"\n", &[]);
    let (kind, message, line, _) = last_error(&msgs);
    assert_eq!(
        (kind, line),
        (ErrorKind::Exception, Some(2)),
        "{}",
        show(&msgs)
    );
    assert!(message.starts_with("TypeError"), "{message}");
}

#[test]
fn python_uncaught_exception_message_and_line() {
    let msgs = py_run(
        "def main(v):\n    x = 1\n    raise ValueError(\"no\")\n",
        &[],
    );
    assert_eq!(
        last_error(&msgs),
        (
            ErrorKind::Exception,
            "ValueError: no".to_owned(),
            Some(3),
            None
        ),
        "{}",
        show(&msgs)
    );

    // Eccezione senza testo; eccezione nella libreria: riga dello script.
    let msgs = py_run("def main(v):\n    raise RuntimeError\n", &[]);
    assert_eq!(last_error(&msgs).1, "RuntimeError", "{}", show(&msgs));
    let msgs = py_run(
        "import json\n\ndef main(v):\n    return json.loads(\"{\")\n",
        &[],
    );
    let (kind, message, line, _) = last_error(&msgs);
    assert_eq!(
        (kind, line),
        (ErrorKind::Exception, Some(4)),
        "{}",
        show(&msgs)
    );
    assert!(message.starts_with("JSONDecodeError"), "{message}");

    // Messaggio al più di 512 caratteri; `SystemExit` è un'eccezione.
    let msgs = py_run("def main(v):\n    raise ValueError(\"x\" * 2000)\n", &[]);
    assert_eq!(last_error(&msgs).1.chars().count(), 512, "{}", show(&msgs));
    let msgs = py_run("def main(v):\n    raise SystemExit(3)\n", &[]);
    assert_eq!(last_error(&msgs).0, ErrorKind::Exception, "{}", show(&msgs));
    // Errore al livello superiore: riga del livello superiore.
    let msgs = py_run("x = 1\ny = 1 / 0\n", &[]);
    let (kind, message, line, _) = last_error(&msgs);
    assert_eq!(
        (kind, line),
        (ErrorKind::Exception, Some(2)),
        "{}",
        show(&msgs)
    );
    assert!(message.starts_with("ZeroDivisionError"), "{message}");
}

#[test]
fn python_allowed_imports_work() {
    let code = r##"
import json, re, datetime, time, math, base64, binascii, hashlib, string, struct
import collections, functools, itertools, operator
from json import dumps

def main(v):
    out = [
        dumps({"a": 1}),
        re.sub(r"\d", "#", "a1"),
        datetime.date(2026, 12, 19).isoformat(),
        str(time.time() > 0),
        str(math.sqrt(16)),
        base64.b64encode(b"hi").decode(),
        binascii.hexlify(b"hi").decode(),
        hashlib.sha256(b"hi").hexdigest()[:8],
        string.ascii_lowercase[:3],
        struct.pack(">H", 258).hex(),
        str(collections.Counter("aab")["a"]),
        str(functools.reduce(operator.add, [1, 2, 3])),
        str(list(itertools.islice(itertools.count(), 3))),
        str(operator.mul(2, 3)),
    ]
    return {"vars": {"r": "|".join(out)}}
"##;
    let msgs = py_run(code, &["r"]);
    assert_eq!(
        result_vars(&msgs)["r"],
        "{\"a\": 1}|a#|2026-12-19|True|4.0|aGk=|6869|8f434346|abc|0102|2|6|[0, 1, 2]|6",
        "{}",
        show(&msgs)
    );
}

#[test]
fn python_disallowed_imports_fail() {
    let code = r#"
def main(v):
    out = []
    probes = [
        "import os", "import sys", "import socket", "import subprocess", "import ctypes",
        "import marshal", "import gc", "import _io", "import _muspell_prelude",
        "import typing", "from . import x", "import os.path", "from sys import modules",
        "__import__('os')", "eval(\"__import__('os')\", {})",
    ]
    for p in probes:
        try:
            eval(compile(p, "script", "exec"))
            out.append("importato")
        except ImportError as e:
            out.append(str(e) + "|" + str(e.name))
    return {"vars": {"r": "\n".join(out)}}
"#;
    let msgs = py_run(code, &["r"]);
    let got = result_vars(&msgs)["r"].clone();
    let expected = [
        "os",
        "sys",
        "socket",
        "subprocess",
        "ctypes",
        "marshal",
        "gc",
        "_io",
        "_muspell_prelude",
        "typing",
        ".",
        "os.path",
        "sys",
        "os",
        "os",
    ]
    .map(|name| format!("modulo non ammesso negli script: {name}|{name}"));
    assert_eq!(got.lines().collect::<Vec<_>>(), expected, "{got}");

    // Non catturato: `exception` col testo.
    let msgs = py_run("import os\n\ndef main(v):\n    pass\n", &[]);
    let (kind, message, line, _) = last_error(&msgs);
    assert_eq!(
        (kind, line),
        (ErrorKind::Exception, Some(1)),
        "{}",
        show(&msgs)
    );
    assert_eq!(message, "ImportError: modulo non ammesso negli script: os");
}

#[test]
fn python_removed_builtins_are_name_errors() {
    let code = r#"
def main(v):
    out = []
    for name in ["print", "open", "input", "help", "breakpoint", "exit", "quit"]:
        try:
            eval(name)
            out.append(name + ":presente")
        except NameError:
            out.append(name + ":NameError")
    return {"vars": {"r": ",".join(out)}}
"#;
    let msgs = py_run(code, &["r"]);
    assert_eq!(
        result_vars(&msgs)["r"],
        "print:NameError,open:NameError,input:NameError,help:NameError,breakpoint:NameError,exit:NameError,quit:NameError",
    );
    let msgs = py_run("def main(v):\n    print(\"x\")\n", &[]);
    let (kind, message, line, _) = last_error(&msgs);
    assert_eq!(
        (kind, line),
        (ErrorKind::Exception, Some(2)),
        "{}",
        show(&msgs)
    );
    assert!(message.starts_with("NameError"), "{message}");
}

#[test]
fn python_removed_functions_are_attribute_errors() {
    let code = r#"
import time

def main(v):
    out = []
    for call in [
        lambda: time.sleep(0),
        lambda: time.get_clock_info("time"),
        lambda: time.clock_getres(time.CLOCK_MONOTONIC),
        lambda: time.clock_settime(time.CLOCK_REALTIME, 0.0),
        lambda: time.clock_settime_ns(time.CLOCK_REALTIME, 0),
    ]:
        try:
            call()
            out.append("chiamata")
        except AttributeError:
            out.append("AttributeError")
    out.append(str(any(hasattr(time, n) for n in ["sleep", "get_clock_info", "clock_getres", "clock_settime", "clock_settime_ns"])))
    return {"vars": {"r": ",".join(out)}}
"#;
    let msgs = py_run(code, &["r"]);
    assert_eq!(
        result_vars(&msgs)["r"],
        "AttributeError,AttributeError,AttributeError,AttributeError,AttributeError,False"
    );
}

#[test]
fn python_stdlib_survives_the_filter() {
    let code = r#"
import time, datetime, hashlib, json, re, base64, binascii, math, struct

def main(v):
    failed = []
    def call(name, f, *a, **k):
        try:
            f(*a, **k)
        except Exception as e:
            failed.append(name + ":" + type(e).__name__)
    t = time.time()
    st = time.gmtime(t)
    args = {
        "asctime": (st,), "ctime": (t,), "gmtime": (t,), "localtime": (t,),
        "mktime": (time.localtime(t),), "strftime": ("%Y-%m-%d %H:%M:%S %Z %z", st),
        "strptime": ("2026-12-19", "%Y-%m-%d"),
        "clock_gettime": (time.CLOCK_MONOTONIC,), "clock_gettime_ns": (time.CLOCK_REALTIME,),
        "struct_time": ((2026, 12, 19, 0, 0, 0, 0, 0, 0),),
    }
    names = sorted(n for n in dir(time) if not n.startswith("_") and callable(getattr(time, n)))
    for n in names:
        call("time." + n, getattr(time, n), *args.get(n, ()))
    D = datetime.datetime
    now = D.now()
    for name, f in [
        ("now", lambda: D.now()), ("now_utc", lambda: D.now(datetime.timezone.utc)),
        ("utcnow", lambda: D.utcnow()), ("today", lambda: D.today()),
        ("astimezone", lambda: now.astimezone()), ("fromtimestamp", lambda: D.fromtimestamp(t)),
        ("utcfromtimestamp", lambda: D.utcfromtimestamp(t)), ("timestamp", lambda: now.timestamp()),
        ("strftime", lambda: now.strftime("%Y-%m-%d %H:%M:%S %Z %z %c")),
        ("strptime", lambda: D.strptime("2026-12-19 10:00", "%Y-%m-%d %H:%M")),
        ("date.today", lambda: datetime.date.today()), ("isoformat", lambda: now.isoformat()),
        ("fromisoformat", lambda: D.fromisoformat("2026-12-19T10:00:00+01:00")),
        ("ctime", lambda: now.ctime()), ("timetuple", lambda: now.timetuple()),
    ]:
        call("datetime." + name, f)
    for name in sorted(hashlib.algorithms_available):
        call("hashlib.new." + name, lambda: hashlib.new(name, b"x").digest(16) if name.startswith("shake") else hashlib.new(name, b"x").hexdigest())
    call("json", lambda: json.loads(json.dumps({"a": [1, 2.5, None, "à"]}, indent=2)))
    call("re", lambda: (re.compile(r"(\w+)@(\w+)").search("a b@c").groups(), re.sub(r"\s+", " ", "a  b"), re.findall(r"\d", "a1b2"), re.split(",", "a,b"), re.fullmatch(r"[a-z]+", "abc")))
    call("base64", lambda: (base64.b64decode(base64.b64encode(b"x")), base64.urlsafe_b64encode(b"\xff"), base64.b32encode(b"x"), base64.b16encode(b"x"), base64.a85encode(b"x"), base64.b85encode(b"x")))
    call("binascii", lambda: (binascii.crc32(b"x"), binascii.unhexlify("00ff"), binascii.b2a_base64(b"x")))
    call("math", lambda: (math.sqrt(2), math.log(10), math.exp(1), math.sin(1), math.pow(2, 10), math.factorial(20), math.gcd(12, 18), math.isqrt(99), math.fsum([0.1] * 10), math.atan2(1, 1), math.hypot(3, 4), math.lgamma(5)))
    call("struct", lambda: (struct.unpack("<IHd", struct.pack("<IHd", 1, 2, 3.0)), struct.calcsize("q")))
    return {"vars": {"r": ",".join(failed), "n": str(len(names))}}
"#;
    let msgs = py_run(code, &["r", "n"]);
    let vars = result_vars(&msgs);
    eprintln!("time: {} funzioni; fallite: {:?}", vars["n"], vars["r"]);
    // `strptime` vuole `_strptime`, fuori dalla libreria congelata: eccezione
    // leggibile, non SIGSYS.
    assert_eq!(
        vars["r"], "time.strptime:ImportError,datetime.strptime:ImportError",
        "{}",
        vars["r"]
    );
}

#[test]
fn python_time_is_utc() {
    let code = r#"
import time, datetime

def main(v):
    return {"vars": {
        "z": time.localtime().tm_zone,
        "o": str(datetime.datetime.now().astimezone().utcoffset()),
        "tz": str(time.timezone),
    }}
"#;
    let msgs = py_run(code, &["z", "o", "tz"]);
    let vars = result_vars(&msgs);
    assert_eq!(vars["z"], "UTC");
    assert_eq!(vars["o"], "0:00:00");
    assert_eq!(vars["tz"], "0");
}

#[test]
fn python_cannot_write_stdout_outside_frames() {
    let code = format!(
        r#"
def main(v):
    out = []
    def attempt(name, f):
        try:
            f()
            out.append(name + ":riuscito")
        except BaseException as e:
            out.append(name + ":" + type(e).__name__)
    sys = {REACH_SYS}
    b = __builtins__ if isinstance(__builtins__, dict) else __builtins__.__dict__
    attempt("print", lambda: print("FUORI"))
    attempt("builtins.print", lambda: b["print"]("FUORI"))
    attempt("stdout", lambda: sys.stdout.write("FUORI"))
    attempt("__stdout__", lambda: sys.__stdout__.write("FUORI"))
    attempt("_io.open", lambda: sys.modules["_io"].open(1, "w").write("FUORI"))
    attempt("_io.FileIO", lambda: sys.modules["_io"].FileIO(1, "w").write(b"FUORI"))
    attempt("open", lambda: open(1, "w"))
    return {{"vars": {{"r": ",".join(out)}}}}
"#
    );
    // `recv` decodifica ogni cornice: byte estranei su stdout la romperebbero.
    let msgs = py_run(&code, &["r"]);
    let r = result_vars(&msgs)["r"].clone();
    eprintln!("{r}");
    assert!(!r.contains("riuscito"), "{r}");
}

#[test]
fn python_introspection_reaches_no_file() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let target = dir.join(format!("muspell-python-segreto-{}", std::process::id()));
    let marker = format!("SEGRETO-{}", std::process::id());
    std::fs::write(&target, &marker).expect("file del test");
    let target_str = target.to_str().expect("percorso UTF-8");
    let code = format!(
        r#"
TARGET = {target_str:?}

def main(v):
    out = []
    def attempt(name, f):
        try:
            out.append(name + ":" + repr(f())[:200])
        except BaseException as e:
            out.append(name + ":" + type(e).__name__)
    sys = {REACH_SYS}
    mods = sys.modules
    subs = ().__class__.__base__.__subclasses__()
    names = sorted(c.__name__ for c in subs)
    out.append("FileIO" in names and "FileIO:presente" or "FileIO:assente")
    for m in ["os", "posix", "_posixsubprocess", "_socket", "_ctypes", "_signal", "fcntl"]:
        out.append(m + ":" + str(m in mods))
    b = __builtins__ if isinstance(__builtins__, dict) else __builtins__.__dict__
    attempt("builtins.open", lambda: b["open"](TARGET).read())
    attempt("_io.open", lambda: mods["_io"].open(TARGET).read())
    attempt("_io.open_code", lambda: mods["_io"].open_code(TARGET).read())
    ext = mods.get("_frozen_importlib_external")
    if ext is not None:
        attempt("FileLoader", lambda: ext.FileLoader("x", TARGET).get_data(TARGET))
        attempt("SourceFileLoader", lambda: ext.SourceFileLoader("x", TARGET).get_data(TARGET))
        attempt("_path_stat", lambda: ext._path_stat(TARGET))
    if "linecache" in mods:
        attempt("linecache", lambda: mods["linecache"].getlines(TARGET))
    attempt("import_path", lambda: (sys.path.append("/"), __import__("os")))
    attempt("marshal", lambda: mods["marshal"].loads(mods["marshal"].dumps(compile("1", "x", "eval"))))
    attempt("frame", lambda: sys._getframe().f_back)
    return {{"vars": {{"r": "\n".join(out)}}}}
"#
    );
    let msgs = py_run(&code, &["r"]);
    let r = result_vars(&msgs)["r"].clone();
    std::fs::remove_file(&target).ok();
    eprintln!("{r}");
    assert!(!r.contains(&marker), "{r}");
    assert!(r.contains("FileIO:assente"), "{r}");
    for m in [
        "os",
        "posix",
        "_posixsubprocess",
        "_socket",
        "_ctypes",
        "_signal",
        "fcntl",
    ] {
        assert!(r.contains(&format!("{m}:False")), "{m}: {r}");
    }
}

/// 48 MiB di puntatori (`[0] * 6 Mi`) stanno sotto il tetto, 80 MiB no.
#[test]
fn python_heap_cap_is_64_mib() {
    let msgs = py_run(
        "def main(v):\n    x = [0] * (6 * 1024 * 1024)\n    return {\"vars\": {\"n\": str(len(x))}}\n",
        &["n"],
    );
    assert_eq!(result_vars(&msgs)["n"], "6291456", "{}", show(&msgs));
    for code in [
        "def main(v):\n    x = [0] * (10 * 1024 * 1024)\n",
        "def main(v):\n    x = bytearray(80 * 1024 * 1024)\n",
        "def main(v):\n    x = \"x\" * 10**12\n",
    ] {
        let msgs = py_run(code, &[]);
        assert_eq!(
            last_error(&msgs).0,
            ErrorKind::Memory,
            "{code}: {}",
            show(&msgs)
        );
    }
}

/// Esaurimento del tetto (§11.5): `error` `memory`, oppure, nei percorsi non
/// fallibili di RustPython (crescita con `realloc`), SIGABRT con stderr che
/// inizia con «memory allocation of», che il server traduce in `memory` (P10).
fn assert_memory_outcome(code: &str) -> &'static str {
    let started = Instant::now();
    let (msgs, exit) = run_init(py_init(Mode::Run, code));
    assert!(started.elapsed() < Duration::from_secs(4), "{code}");
    assert_ready(msgs.first());
    match (exit.code, exit.signal) {
        (Some(0), None) => {
            assert_eq!(
                last_error(&msgs).0,
                ErrorKind::Memory,
                "{code}: {}",
                show(&msgs)
            );
            "memory"
        }
        (None, Some(libc::SIGABRT)) => {
            assert!(
                exit.stderr.starts_with("memory allocation of "),
                "{code}: {exit:?}"
            );
            assert_eq!(msgs.len(), 1, "{code}: {}", show(&msgs));
            "abort"
        }
        _ => panic!("{code}: {exit:?} {}", show(&msgs)),
    }
}

#[test]
fn python_realloc_growth_hits_cap() {
    for code in [
        "def main(v):\n    b = bytearray()\n    while True:\n        b.extend(b\"x\" * 1048576)\n",
        "def main(v):\n    a = []\n    while True:\n        a.append(0)\n",
        "def main(v):\n    a = []\n    while True:\n        a.append(\"x\" * 65536)\n",
        "def main(v):\n    s = \"\"\n    while True:\n        s += \"x\" * 1000000\n",
        "def main(v):\n    d = {}\n    i = 0\n    while True:\n        d[i] = i\n        i += 1\n",
    ] {
        let outcome = assert_memory_outcome(code);
        eprintln!("{outcome}: {code:?}");
    }
}

#[test]
fn python_memory_error_catchable() {
    let code = r#"
def main(v):
    try:
        x = [0] * (10 * 1024 * 1024)
        r = "preso"
    except MemoryError:
        r = "ripreso"
    y = [0] * 1000
    return {"vars": {"r": r + ":" + str(len(y))}}
"#;
    let msgs = py_run(code, &["r"]);
    assert_eq!(result_vars(&msgs)["r"], "ripreso:1000", "{}", show(&msgs));
}

#[test]
fn python_recursion_is_an_exception() {
    let msgs = py_run(
        "def f(n):\n    return f(n + 1)\n\ndef main(v):\n    f(0)\n",
        &[],
    );
    let (kind, message, ..) = last_error(&msgs);
    assert_eq!(kind, ErrorKind::Exception, "{}", show(&msgs));
    assert!(message.starts_with("RecursionError"), "{message}");
}

#[test]
fn python_infinite_loop_is_killed() {
    let deadline_ms = 1000;
    let code = "def main(v):\n    while True:\n        pass\n";
    // Il server uccide al tempo: a 900 ms il processo è ancora vivo e muto.
    let mut init = py_init(Mode::Run, code);
    init.deadline_ms = deadline_ms;
    let started = Instant::now();
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init));
    assert_ready(child.recv().as_ref());
    std::thread::sleep(Duration::from_millis(900).saturating_sub(started.elapsed()));
    assert!(
        child.process.try_wait().expect("try_wait").is_none(),
        "uscito prima del tempo"
    );
    std::thread::sleep(Duration::from_millis(deadline_ms).saturating_sub(started.elapsed()));
    child.process.kill().expect("uccisione");
    let status = child.process.wait().expect("wait");
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status:?}");
    assert!(child.recv().is_none(), "nessun messaggio dopo ready");

    // Senza il server: `RLIMIT_CPU` (morbido: tempo + 1 s) lo chiude entro 3 s.
    let mut init = py_init(Mode::Run, code);
    init.deadline_ms = deadline_ms;
    let started = Instant::now();
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init));
    assert_ready(child.recv().as_ref());
    let status = loop {
        if let Some(status) = child.process.try_wait().expect("try_wait") {
            break status;
        }
        assert!(started.elapsed() < Duration::from_secs(3), "vivo dopo 3 s");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        matches!(status.signal(), Some(libc::SIGXCPU | libc::SIGKILL)),
        "{status:?}"
    );
}

/// Script della §12.1 (con la funzione d'appoggio `quote`): tempo fino a
/// `ready` e fino alla prima cornice `http`, cioè dentro `main(vars)`, 10
/// corse; la risposta del CRM la dà il test.
#[test]
fn python_startup_is_within_budget() {
    let code = r#"
def quote(s):
    return "".join(c if c.isalnum() else "%%%02X" % ord(c) for c in s)

def main(vars):
    r = http.request(
        "https://crm.example.com/clienti/" + quote(vars["caller.number"]),
        credential="crm",
    )
    if r.status != 200:
        log.warn("CRM: %d" % r.status)
        return None
    c = r.json()
    scadute = len([f for f in c["fatture"] if f["scaduta"] and f["giorni"] > 30])
    if scadute > 2 and not c["premium"]:
        return {"vars": {"moroso": "si"}, "destination": "amministrazione"}
    return {"vars": {"moroso": "no"}}
"#;
    let crm = r#"{"premium": false, "fatture": [{"scaduta": true, "giorni": 40}, {"scaduta": true, "giorni": 31}, {"scaduta": true, "giorni": 90}]}"#;
    let mut ready = Vec::new();
    let mut first_http = Vec::new();
    for _ in 0..10 {
        let mut init = py_init(Mode::Run, code);
        init.outputs = vec!["moroso".to_owned()];
        init.destinations = vec!["amministrazione".to_owned()];
        init.http_grants = vec!["crm".to_owned()];
        let started = Instant::now();
        let mut child = spawn(&["run"]);
        child.send(&ServerMsg::Init(init));
        assert_ready(child.recv().as_ref());
        ready.push(started.elapsed());
        let id = expect_http(&mut child).0;
        first_http.push(started.elapsed());
        reply_http(&mut child, id, 200, &[], crm);
        let msgs = py_finish(child);
        assert_eq!(result_vars(&msgs)["moroso"], "si", "{}", show(&msgs));
    }
    for (name, times) in [
        ("ready", &mut ready),
        ("prima cornice http", &mut first_http),
    ] {
        times.sort();
        eprintln!(
            "avvio Python fino a {name}: mediana {:?}, p95 {:?}, massimo {:?}",
            times[times.len() / 2],
            times[(times.len() * 95).div_ceil(100) - 1],
            times[times.len() - 1]
        );
        for t in times.iter() {
            assert!(*t < Duration::from_millis(250), "{name}: {t:?}");
        }
    }
}

/// Moduli nativi registrati (§13.2): quelli dei Valori più gli integrati di
/// `rustpython-vm` 0.6.0 senza `host_env`, `threading`, `stdio` (niente `os`,
/// `posix`, `_socket`, `_signal`, `_thread`, `_ctypes`). Più
/// `_sysconfigdata_t_linux_x86_64-linux-<gnu|musl>`, che dipende dalla libc.
const BUILTIN_MODULES: &[&str] = &[
    "_abc",
    "_ast",
    "_codecs",
    "_collections",
    "_functools",
    "_imp",
    "_interpchannels",
    "_interpqueues",
    "_interpreters",
    "_io",
    "_operator",
    "_sre",
    "_stat",
    "_string",
    "_symtable",
    "_sysconfig",
    "_sysconfigdata",
    "_testinternalcapi",
    "_types",
    "_typing",
    "_warnings",
    "_weakref",
    "atexit",
    "builtins",
    "errno",
    "gc",
    "itertools",
    "marshal",
    "sys",
    "time",
];

/// Prefisso del modulo `_sysconfigdata` legato alla libc.
const SYSCONFIGDATA_LIBC: &str = "_sysconfigdata_t_linux_x86_64-linux-";

#[test]
fn python_native_modules_are_the_documented_ones() {
    let code = format!(
        "def main(v):\n    sys = {REACH_SYS}\n    return {{\"vars\": {{\"r\": \",\".join(sorted(sys.builtin_module_names))}}}}\n"
    );
    let msgs = py_run(&code, &["r"]);
    let got = result_vars(&msgs)["r"].clone();
    let mut got: BTreeSet<&str> = got.split(',').collect();
    let libc: Vec<&str> = got
        .iter()
        .copied()
        .filter(|name| name.starts_with(SYSCONFIGDATA_LIBC))
        .collect();
    assert!(
        matches!(libc.as_slice(), [one] if one.ends_with("gnu") || one.ends_with("musl")),
        "{libc:?}"
    );
    got.remove(libc[0]);
    let expected: BTreeSet<&str> = NATIVES.iter().chain(BUILTIN_MODULES).copied().collect();
    assert_eq!(got, expected);
}

/// Moduli nativi dei Valori (`py::NATIVE_MODULES`).
const NATIVES: &[&str] = &[
    "_json",
    "math",
    "binascii",
    "_datetime",
    "_hashlib",
    "_md5",
    "_sha1",
    "_sha256",
    "_sha512",
    "_sha3",
    "_blake2",
    "_struct",
];

// --- Libreria `log`, `http`, `exec` (Task 5, §12.2, P5) --------------------

/// Funzione Python `natives_of(f)`: le native (`log`, `http`, `exec`) chiuse
/// nella funzione `f` della libreria, raggiunte per introspezione (§12.3: il
/// prelude non è una barriera).
const NATIVES_OF: &str = r#"
def natives_of(f):
    return [
        c.cell_contents
        for c in (f.__closure__ or ())
        if type(c.cell_contents).__name__ == "builtin_function_or_method"
        and getattr(c.cell_contents, "__name__", None) in ("log", "http", "exec", "db")
    ]
"#;

/// Processo Python avviato con `tweak` su `init`, dopo `ready`.
fn py_child(code: &str, tweak: impl FnOnce(&mut Init)) -> Child {
    let mut init = py_init(Mode::Run, code);
    tweak(&mut init);
    let mut child = spawn(&["run"]);
    child.send(&ServerMsg::Init(init));
    assert_ready(child.recv().as_ref());
    child
}

/// Messaggi fino all'uscita, che dev'essere 0.
fn py_finish(mut child: Child) -> Vec<ChildMsg> {
    let msgs = child.recv_all();
    let exit = child.finish();
    assert_eq!(
        (exit.code, exit.signal),
        (Some(0), None),
        "{exit:?} {}",
        show(&msgs)
    );
    msgs
}

/// Campi della prossima cornice, che dev'essere `http`.
#[allow(clippy::type_complexity)]
fn expect_http(
    child: &mut Child,
) -> (
    u32,
    String,
    String,
    Vec<(String, String)>,
    Option<String>,
    Option<String>,
    u64,
) {
    match child.recv() {
        Some(ChildMsg::Http {
            id,
            method,
            url,
            headers,
            body,
            credential,
            timeout_ms,
        }) => (id, method, url, headers, body, credential, timeout_ms),
        other => panic!("atteso http: {}", show(other.as_slice())),
    }
}

fn reply_http(child: &mut Child, id: u32, status: u16, headers: &[(&str, &str)], body: &str) {
    child.send(&ServerMsg::HttpReply {
        id,
        ok: Some(HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            body: body.to_owned(),
        }),
        err: None,
    });
}

fn reply_http_err(child: &mut Child, id: u32, code: &str) {
    child.send(&ServerMsg::HttpReply {
        id,
        ok: None,
        err: Some(ReplyError {
            code: code.to_owned(),
        }),
    });
}

fn no_frames(msgs: &[ChildMsg]) {
    assert!(
        !msgs
            .iter()
            .any(|m| matches!(m, ChildMsg::Http { .. } | ChildMsg::Exec { .. })),
        "{}",
        show(msgs)
    );
}

#[test]
fn python_log_lines_and_cap() {
    let msgs = py_run(
        "def main(v):\n    log.warn(\"y\" * 600)\n    log.info(12)\n    for i in range(1, 50):\n        log.info(\"riga %d\" % i)\n",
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
    assert_eq!(logs[1], (LogLevel::Info, "12".to_owned()));
    assert_eq!(logs[2], (LogLevel::Info, "riga 1".to_owned()));
    assert_eq!(logs[49], (LogLevel::Info, "riga 48".to_owned()));
    assert_eq!(logs[50].0, LogLevel::Warn);
    assert!(logs[50].1.contains("50"), "{}", logs[50].1);
    assert!(matches!(msgs.last(), Some(ChildMsg::Result { .. })));
}

#[test]
fn python_http_request_frame() {
    let code = r#"
def main(v):
    r = http.request(
        "https://crm.example.com/c",
        method="post",
        headers={"X-A": "1"},
        body={"k": 1},
        credential="crm",
        timeout_ms=500,
    )
    s = http.request(
        "https://crm.example.com/d",
        headers={"content-type": "text/plain"},
        body=[1, "è"],
    )
    t = http.request("https://crm.example.com/e", body="testo")
    return {"vars": {"s": "%d %d %d" % (r.status, s.status, t.status)}}
"#;
    let mut child = py_child(code, |init| init.outputs = vec!["s".to_owned()]);
    let (id, method, url, headers, body, credential, timeout_ms) = expect_http(&mut child);
    assert_eq!(method, "POST");
    assert_eq!(url, "https://crm.example.com/c");
    assert_eq!(
        headers,
        [
            ("X-A".to_owned(), "1".to_owned()),
            ("Content-Type".to_owned(), "application/json".to_owned()),
        ]
    );
    assert_eq!(body.as_deref(), Some(r#"{"k":1}"#));
    assert_eq!(credential.as_deref(), Some("crm"));
    assert_eq!(timeout_ms, 500);
    reply_http(&mut child, id, 200, &[], "");

    let (id, method, _, headers, body, credential, timeout_ms) = expect_http(&mut child);
    assert_eq!(method, "GET");
    assert_eq!(
        headers,
        [("content-type".to_owned(), "text/plain".to_owned())]
    );
    assert_eq!(body.as_deref(), Some(r#"[1,"è"]"#));
    assert_eq!(credential, None);
    assert!(timeout_ms > 500 && timeout_ms <= 4900, "{timeout_ms}");
    reply_http(&mut child, id, 201, &[], "");

    let (id, _, _, headers, body, _, _) = expect_http(&mut child);
    assert!(headers.is_empty(), "{headers:?}");
    assert_eq!(body.as_deref(), Some("testo"));
    reply_http(&mut child, id, 202, &[], "");

    let msgs = py_finish(child);
    assert_eq!(result_vars(&msgs)["s"], "200 201 202", "{}", show(&msgs));
}

#[test]
fn python_http_response_object() {
    let code = r#"
def main(v):
    r = http.request("https://crm.example.com/c")
    out = []
    def attempt(name, f):
        try:
            f()
            out.append(name + ":scritto")
        except AttributeError:
            out.append(name + ":AttributeError")
    def assign():
        r.status = 200
    def remove():
        del r.body
    def add():
        r.altro = 1
    attempt("status", assign)
    attempt("del", remove)
    attempt("nuovo", add)
    try:
        r.headers["x-a"] = "3"
        out.append("headers:scritto")
    except TypeError:
        out.append("headers:TypeError")
    return {"vars": {
        "status": r.status,
        "tipo": type(r.status).__name__,
        "h": r.headers["x-a"],
        "nomi": ",".join(sorted(r.headers)),
        "body": r.body,
        "json": r.json()["n"],
        "ro": ",".join(out),
    }}
"#;
    let mut child = py_child(code, |init| {
        init.outputs = ["status", "tipo", "h", "nomi", "body", "json", "ro"]
            .map(str::to_owned)
            .to_vec();
    });
    let id = expect_http(&mut child).0;
    reply_http(
        &mut child,
        id,
        404,
        &[("X-A", "1"), ("x-a", "2"), ("Server", "prova")],
        r#"{"n": 7}"#,
    );
    let msgs = py_finish(child);
    let v = result_vars(&msgs);
    assert_eq!(v["status"], "404");
    assert_eq!(v["tipo"], "int");
    assert_eq!(v["h"], "1, 2");
    assert_eq!(v["nomi"], "server,x-a");
    assert_eq!(v["body"], r#"{"n": 7}"#);
    assert_eq!(v["json"], "7");
    assert_eq!(
        v["ro"],
        "status:AttributeError,del:AttributeError,nuovo:AttributeError,headers:TypeError"
    );
}

#[test]
fn python_http_error_codes() {
    let code = r#"
def main(v):
    out = []
    try:
        http.request("https://altro.example.com/")
        out.append("eseguito")
    except HttpError as e:
        out.append("%s|%s|%s|%s" % (isinstance(e, Exception), type(e).__name__, e.code, str(e)))
    cases = [
        {"headers": 5},
        {"body": 3},
        {"credential": 1},
        {"timeout_ms": -1},
        {"method": 1},
        {"headers": {"X-A": 1}},
        {"headers": {"X-A": None}},
        {"headers": {"X-A": b"1"}},
        {"headers": {1: "a"}},
        {"headers": {"X-A": "\udc80"}},
        {"headers": {"\udc80": "a"}},
        {"body": "\udc80"},
        {"body": {"a": "\udc80"}},
        {"body": b"testo"},
        {"url": "https://x.example.com/\udc80"},
    ]
    for kw in cases:
        url = kw.pop("url", "https://x.example.com/")
        try:
            http.request(url, **kw)
            out.append("eseguito")
        except HttpError as e:
            out.append(e.code)
    try:
        http.request(5)
        out.append("eseguito")
    except HttpError as e:
        out.append(e.code)
    return {"vars": {"r": "\n".join(out)}}
"#;
    let mut child = py_child(code, |init| init.outputs = vec!["r".to_owned()]);
    let id = expect_http(&mut child).0;
    reply_http_err(&mut child, id, "not_granted");
    let msgs = py_finish(child);
    no_frames(&msgs);
    assert_eq!(
        result_vars(&msgs)["r"],
        [
            "True|HttpError|not_granted|richiesta HTTP non riuscita: not_granted".to_owned(),
            ["invalid_request"; 16].join("\n"),
        ]
        .join("\n"),
        "{}",
        show(&msgs)
    );
}

#[test]
fn python_http_limit_counted_in_rust() {
    let code = format!(
        r#"{NATIVES_OF}
def main(v):
    global http
    for i in range(10):
        http.request("https://crm.example.com/%d" % i)
    out = []
    try:
        http.request("https://crm.example.com/11")
        out.append("eseguito")
    except HttpError as e:
        out.append(e.code)
    natives = (natives_of(log.info)[0], natives_of(http.request)[0], natives_of(exec.run)[0], natives_of(db.query)[0])
    sys = {REACH_SYS}
    fresh = {{}}
    sys.modules["_muspell_prelude"].install(natives, fresh)
    http = fresh["http"]
    try:
        http.request("https://crm.example.com/12")
        out.append("eseguito")
    except fresh["HttpError"] as e:
        out.append(e.code)
    out.append(natives[1]('{{"method":"GET","url":"https://x/","headers":[],"body":null,"credential":null,"timeout_ms":null}}'))
    return {{"vars": {{"r": "\n".join(out)}}}}
"#
    );
    let mut child = py_child(&code, |init| init.outputs = vec!["r".to_owned()]);
    for _ in 0..10 {
        let id = expect_http(&mut child).0;
        reply_http(&mut child, id, 200, &[], "");
    }
    let msgs = py_finish(child);
    no_frames(&msgs);
    assert_eq!(
        result_vars(&msgs)["r"],
        "limit\nlimit\n{\"err\":\"limit\"}",
        "{}",
        show(&msgs)
    );
}

#[test]
fn python_exec_run_frame_and_result() {
    let code = r#"
def main(v):
    r = exec.run("cancello", ["--varco", "12"], stdin="dati")
    out = [repr([r.exit, r.signal, r.stdout, r.stderr, r.timed_out, r.truncated])]
    try:
        r.exit = 1
        out.append("scritto")
    except AttributeError:
        out.append("AttributeError")
    try:
        exec.run("altro", [])
        out.append("eseguito")
    except ExecError as e:
        out.append("%s|%s|%s|%s" % (isinstance(e, Exception), type(e).__name__, e.code, str(e)))
    return {"vars": {"r": "\n".join(out)}}
"#;
    let mut child = py_child(code, |init| {
        init.outputs = vec!["r".to_owned()];
        init.exec_grants = vec!["cancello".to_owned(), "altro".to_owned()];
    });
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
        id: second,
        grant,
        args,
        stdin,
    }) = child.recv()
    else {
        panic!("atteso il secondo exec");
    };
    assert_ne!(second, id);
    assert_eq!(grant, "altro");
    assert!(args.is_empty());
    assert_eq!(stdin, None);
    child.send(&ServerMsg::ExecReply {
        id: second,
        ok: None,
        err: Some(ReplyError {
            code: "pending".to_owned(),
        }),
    });
    let msgs = py_finish(child);
    assert_eq!(
        result_vars(&msgs)["r"],
        [
            r"[0, None, 'ok\n', 'attenzione\n', False, True]",
            "AttributeError",
            "True|ExecError|pending|programma non eseguito: pending",
        ]
        .join("\n"),
        "{}",
        show(&msgs)
    );
}

#[test]
fn python_exec_bad_args_no_frame() {
    let code = r#"
def main(v):
    calls = [
        lambda: exec.run(1, []),
        lambda: exec.run("p", "x"),
        lambda: exec.run("p", [1]),
        lambda: exec.run("p", ["a", None]),
        lambda: exec.run("p", ("a",)),
        lambda: exec.run("p", [], stdin=3),
        lambda: exec.run("p", [], stdin=b"x"),
        lambda: exec.run("p", ["\udc80"]),
        lambda: exec.run("p\udc80", []),
        lambda: exec.run("p", [], stdin="\udc80"),
    ]
    out = []
    for f in calls:
        try:
            f()
            out.append("eseguito")
        except ExecError as e:
            out.append(e.code)
    return {"vars": {"r": ",".join(out)}}
"#;
    let msgs = py_run(code, &["r"]);
    no_frames(&msgs);
    assert_eq!(result_vars(&msgs)["r"], ["args"; 10].join(","));
}

#[test]
fn python_exec_shadows_builtin() {
    let code = r#"
def main(v):
    try:
        exec("x = 1")
        r = "eseguito"
    except TypeError:
        r = "TypeError"
    return {"vars": {"r": r}}
"#;
    let msgs = py_run(code, &["r"]);
    no_frames(&msgs);
    assert_eq!(result_vars(&msgs)["r"], "TypeError");
}

#[test]
fn python_natives_not_importable() {
    let code = format!(
        r#"{NATIVES_OF}
def main(v):
    sys = {REACH_SYS}
    natives = natives_of(log.info) + natives_of(log.warn) + natives_of(http.request) + natives_of(exec.run) + natives_of(db.query)
    found = []
    for name, module in list(sys.modules.items()):
        values = getattr(module, "__dict__", None) or {{}}
        for key, value in list(values.items()):
            if any(value is n for n in natives):
                found.append(name + "." + key)
    return {{"vars": {{
        "nomi": ",".join(n.__name__ for n in natives),
        "trovate": ",".join(found),
        "moduli": ",".join(repr(n.__module__) for n in natives),
        "importabili": ",".join(str(n.__module__ in sys.modules) for n in natives),
    }}}}
"#
    );
    let msgs = py_run(&code, &["nomi", "trovate", "moduli", "importabili"]);
    let v = result_vars(&msgs);
    assert_eq!(v["nomi"], "log,log,http,exec,db", "{v:?}");
    assert_eq!(v["trovate"], "", "{v:?}");
    assert_eq!(v["importabili"], "False,False,False,False,False", "{v:?}");
}

#[test]
fn python_exec_limit_counted_in_rust() {
    let code = format!(
        r#"{NATIVES_OF}
def main(v):
    out = []
    for i in range(4):
        try:
            exec.run("cancello", [])
            out.append("eseguito")
        except ExecError as e:
            out.append(e.code)
    native = natives_of(exec.run)[0]
    out.append(native('{{"name":"cancello","args":[],"stdin":null}}'))
    return {{"vars": {{"r": ",".join(out)}}}}
"#
    );
    let mut child = py_child(&code, |init| {
        init.outputs = vec!["r".to_owned()];
        init.limits.max_exec = 3;
    });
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
    let msgs = py_finish(child);
    no_frames(&msgs);
    assert_eq!(
        result_vars(&msgs)["r"],
        r#"not_granted,not_granted,not_granted,limit,{"err":"limit"}"#,
        "{}",
        show(&msgs)
    );
}

/// Numeri non finiti come in JavaScript: nel corpo `NaN` e `Infinity`
/// diventano `null`; un `timeout_ms` infinito o oltre `f64` vale il tempo
/// rimasto.
#[test]
fn python_http_non_finite_numbers() {
    let code = r#"
def main(v):
    nan = float("nan")
    inf = float("inf")
    http.request("https://x.example.com/a", body={"x": nan, "y": [inf, -inf, 1.5, (nan,)]})
    http.request("https://x.example.com/b", timeout_ms=inf)
    http.request("https://x.example.com/c", timeout_ms=10**400)
"#;
    let mut child = py_child(code, |_| {});
    let (id, _, _, _, body, _, _) = expect_http(&mut child);
    assert_eq!(
        body.as_deref(),
        Some(r#"{"x":null,"y":[null,null,1.5,[null]]}"#)
    );
    reply_http(&mut child, id, 200, &[], "");
    for _ in 0..2 {
        let (id, _, _, _, _, _, timeout_ms) = expect_http(&mut child);
        assert!(timeout_ms > 0 && timeout_ms <= 4900, "{timeout_ms}");
        reply_http(&mut child, id, 200, &[], "");
    }
    let msgs = py_finish(child);
    assert!(
        matches!(msgs.last(), Some(ChildMsg::Result { .. })),
        "{}",
        show(&msgs)
    );
}
