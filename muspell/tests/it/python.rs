//! Modo Python di `muspell` (Fase 5, pezzo 5): dipendenze, `Cargo.lock` e
//! libreria congelata (Task 1, P1, P2).

use std::collections::BTreeSet;
use std::path::Path;

use sha2::{Digest, Sha256};
use yggdrasil_sandbox::proto::{ChildMsg, ErrorKind, Language, Mode};

use crate::{init, run_init};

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

/// Fino al Task 4 il linguaggio Python è accettato dal protocollo ma non
/// eseguito: `error` `sandbox` e uscita 3.
#[test]
fn python_init_is_accepted_until_task_4() {
    let mut init = init(Mode::Run, "def main(v):\n    return {}");
    init.language = Language::Python;
    let (msgs, exit) = run_init(init);
    assert_eq!((exit.code, exit.signal), (Some(3), None), "{exit:?}");
    match msgs.as_slice() {
        [ChildMsg::Error { kind, message, .. }] => {
            assert_eq!(*kind, ErrorKind::Sandbox);
            assert_eq!(message, "linguaggio non ancora disponibile");
        }
        other => panic!("atteso un solo error: {other:?}"),
    }
}
