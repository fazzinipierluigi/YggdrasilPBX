//! Il binario `yggdrasil` incorpora il sito della UI web (`target/site`,
//! prodotto da `packaging/ui/build-site.sh`): senza quei file la compilazione
//! si ferma, invece di produrre un server con una UI vuota.

#[path = "build_site_check.rs"]
mod site_check;

use std::path::Path;

fn main() {
    let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/site");
    // Directory: cargo rilancia lo script se cambia qualunque file al suo
    // interno (e sempre, se la directory non esiste).
    println!("cargo::rerun-if-changed={}", site.display());
    println!("cargo::rerun-if-changed=build_site_check.rs");

    let missing = site_check::missing_site_files(&site);
    if !missing.is_empty() {
        println!(
            "cargo::error=asset della UI assenti o vuoti: eseguire packaging/ui/build-site.sh \
             (mancano o sono vuoti in {}: {})",
            site.display(),
            missing.join(", ")
        );
    }
}
