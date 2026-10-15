//! Il binario `yggdrasil` incorpora il sito della UI web (`target/site`,
//! prodotto da `packaging/ui/build-site.sh`): senza quei file la compilazione
//! si ferma, invece di produrre un server con una UI vuota.

use std::path::Path;

/// File del sito che devono esistere (gli stessi che controlla
/// `packaging/ui/build-site.sh`).
const SITE_FILES: [&str; 5] = [
    "pkg/yggdrasil.wasm",
    "pkg/yggdrasil.js",
    "pkg/yggdrasil.css",
    "fonts/InterVariable.woff2",
    "fonts/InterVariable-Italic.woff2",
];

fn main() {
    let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/site");
    // Directory: cargo rilancia lo script se cambia qualunque file al suo
    // interno (e sempre, se la directory non esiste).
    println!("cargo::rerun-if-changed={}", site.display());

    let missing: Vec<&str> = SITE_FILES
        .into_iter()
        .filter(|file| !site.join(file).is_file())
        .collect();
    if !missing.is_empty() {
        println!(
            "cargo::error=asset della UI assenti: eseguire packaging/ui/build-site.sh \
             (mancano in {}: {})",
            site.display(),
            missing.join(", ")
        );
    }
}
