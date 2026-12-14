//! Unico binario dei test d'integrazione del crate: ogni file è un modulo.
//! Un binario per file voleva dire un link dell'intero crate per ciascuno
//! (nel server 94 link da ~4 GB). Lanciare con `packaging/dev/test.sh`
//! (nextest: un processo per test, quindi segnali, variabili d'ambiente e
//! stato globale restano isolati come prima).

mod assignment;
mod breakglass;
mod common;
mod extractor;
mod lock;
mod permission_empty_inventory;
mod role;
mod seed;

/// File di `tests/` compilati come binari separati (`[[test]]` in Cargo.toml).
const SEPARATE_BINARIES: &[&str] = &["permission"];

/// Con `autotests = false` cargo ignora in silenzio un file `tests/<nome>.rs`
/// che non sia dichiarato in `Cargo.toml`: ogni file di test va aggiunto qui
/// come modulo di questo binario (o, solo per ragioni precise, come `[[test]]`).
#[test]
fn every_test_file_is_compiled() {
    yggdrasil_testkit::assert_all_test_files_compiled(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
        include_str!("main.rs"),
        SEPARATE_BINARIES,
    );
}
