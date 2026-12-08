//! Riservatezza dei contatti personali (Fase 3, pezzo 7): nessun accesso
//! diretto alla collezione fuori dai moduli del dominio. Senza MongoDB.

use std::path::{Path, PathBuf};

/// File dei `src/` in cui la collezione può comparire. `contacts/mod.rs` la
/// ri-esporta soltanto.
const ALLOWED: [&str; 5] = [
    "yggdrasil-telephony/src/contacts/personal.rs",
    "yggdrasil-telephony/src/contacts/store.rs",
    "yggdrasil-telephony/src/contacts/mod.rs",
    "yggdrasil-telephony/src/migrations.rs",
    "yggdrasil-server/src/backup/catalog.rs",
];

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn no_raw_personal_collection_access() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut offenders = Vec::new();
    let mut scanned = 0usize;
    for entry in std::fs::read_dir(&crates).unwrap().flatten() {
        let mut files = Vec::new();
        rust_files(&entry.path().join("src"), &mut files);
        for file in files {
            scanned += 1;
            let relative = file
                .strip_prefix(&crates)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let text = std::fs::read_to_string(&file).unwrap();
            let touches = text.contains("\"personal_contacts\"")
                || text.contains("PERSONAL_CONTACTS_COLLECTION");
            if touches && !ALLOWED.contains(&relative.as_str()) {
                offenders.push(relative);
            }
        }
    }
    assert!(scanned > 50, "pochi file letti: {scanned}");
    assert!(
        offenders.is_empty(),
        "accesso diretto a personal_contacts fuori dal dominio: {offenders:?}"
    );
}
