//! Coerenza tra `rust-ui.lock`, i file dei componenti installati e le
//! modifiche locali dichiarate (`packaging/ui/rust-ui-add.sh`).

use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

/// Una riga del lock: percorso (relativo al crate), URL del registro, sha256
/// del file installato, sha256 del registro, nota della modifica locale.
struct Row {
    path: String,
    sha256: String,
    registry_sha256: String,
    note: String,
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_lock() -> Vec<Row> {
    let text = fs::read_to_string(crate_dir().join("rust-ui.lock"))
        .unwrap_or_else(|e| panic!("rust-ui.lock non leggibile: {e}"));
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            assert!(c.len() == 5, "riga del lock con {} colonne: {l}", c.len());
            Row {
                path: c[0].to_owned(),
                sha256: c[2].to_owned(),
                registry_sha256: c[3].to_owned(),
                note: c[4].to_owned(),
            }
        })
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn read_installed(row: &Row) -> String {
    fs::read_to_string(crate_dir().join(&row.path))
        .unwrap_or_else(|e| panic!("{} non leggibile: {e}", row.path))
}

#[test]
fn lock_matches_installed_files() {
    let rows = read_lock();
    assert!(!rows.is_empty(), "il lock è vuoto");
    for row in &rows {
        let bytes = fs::read(crate_dir().join(&row.path))
            .unwrap_or_else(|e| panic!("{} non leggibile: {e}", row.path));
        assert_eq!(
            sha256_hex(&bytes),
            row.sha256,
            "{} non coincide con il lock: rilancia rust-ui-add.sh o dichiara la modifica",
            row.path
        );
    }
}

#[test]
fn modified_files_are_declared() {
    for row in read_lock() {
        if row.sha256 == row.registry_sha256 {
            continue;
        }
        assert!(
            !row.note.is_empty(),
            "{} diverge dal registro senza nota nel lock",
            row.path
        );
        assert!(
            read_installed(&row).contains("// yggdrasil:"),
            "{} diverge dal registro senza commento `// yggdrasil:`",
            row.path
        );
    }
}

#[test]
fn select_native_takes_a_name() {
    let row = read_lock()
        .into_iter()
        .find(|r| r.path.ends_with("components/ui/select_native.rs"))
        .unwrap_or_else(|| panic!("select_native non è nel lock"));
    let code = read_installed(&row);
    assert!(
        code.contains("name: Option<String>"),
        "manca la prop `name`"
    );
    assert!(code.contains("attr:name"), "`name` non arriva al <select>");
    assert!(
        row.sha256 != row.registry_sha256,
        "la modifica non è dichiarata"
    );
}
