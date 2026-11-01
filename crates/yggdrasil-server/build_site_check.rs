//! Controllo degli asset del sito della UI, condiviso fra `build.rs` e il
//! test `tests/build_site_check.rs` (incluso con `#[path]`).

use std::path::Path;

/// File del sito che devono esistere (gli stessi che controlla
/// `packaging/ui/build-site.sh`).
pub const SITE_FILES: [&str; 8] = [
    "pkg/yggdrasil.wasm",
    "pkg/yggdrasil.js",
    "pkg/yggdrasil.css",
    "fonts/InterVariable.woff2",
    "fonts/InterVariable-Italic.woff2",
    "app_components/lazy_load_sonner.js",
    "app_components/sonner.js",
    "brand/yggdrasil.svg",
];

/// File di [`SITE_FILES`] assenti in `site`, che non sono file regolari o
/// che sono vuoti (un sito costruito a metà), come `[ -s ]` in
/// `build-site.sh`.
pub fn missing_site_files(site: &Path) -> Vec<&'static str> {
    SITE_FILES
        .into_iter()
        .filter(|file| {
            !std::fs::metadata(site.join(file))
                .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
        })
        .collect()
}
