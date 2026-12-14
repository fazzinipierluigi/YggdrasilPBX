//! Unico binario dei test d'integrazione del crate: ogni file è un modulo.
//! Un binario per file voleva dire un link dell'intero crate per ciascuno
//! (nel server 94 link da ~4 GB). Lanciare con `packaging/dev/test.sh`
//! (nextest: un processo per test, quindi segnali, variabili d'ambiente e
//! stato globale restano isolati come prima).

mod call_apps_text;
mod calls_dashboard_platform;
mod cdr_page;
mod classes_devices_pages;
mod cti_page;
mod manage;
mod manage_pages;
mod no_raw_controls;
mod recordings_page;
mod routing_pages;
mod routing_text;
mod rust_ui_lock;
mod security_page;
mod security_text;
mod ssr;
mod trunks_routes_pages;
mod webphone_page;

/// File di `tests/` compilati come binari separati (`[[test]]` in Cargo.toml).
const SEPARATE_BINARIES: &[&str] = &[];

/// Con `autotests = false` cargo ignora in silenzio un file `tests/<nome>.rs`
/// che non sia dichiarato in `Cargo.toml`: ogni file di test va aggiunto qui
/// come modulo di questo binario (o, solo per ragioni precise, come `[[test]]`).
#[test]
fn every_test_file_is_compiled() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let main = include_str!("main.rs");
    let mut missing = Vec::new();
    for (dir, allowed) in [
        (tests.clone(), SEPARATE_BINARIES),
        (tests.join("it"), &["main"][..]),
    ] {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "rs") {
                let stem = path.file_stem().unwrap().to_str().unwrap().to_owned();
                let declared = dir != tests && main.contains(&format!("mod {stem};"));
                if !allowed.contains(&stem.as_str()) && !declared {
                    missing.push(path.display().to_string());
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "file di test non compilati: {missing:?}"
    );
}
