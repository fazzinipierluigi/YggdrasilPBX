//! Il controllo degli asset di `build.rs` rifiuta file assenti e file vuoti
//! (un sito costruito a metà): la build si ferma invece di incorporare una
//! UI vuota.

#[path = "../../build_site_check.rs"]
mod site_check;

use site_check::{SITE_FILES, missing_site_files};

fn fresh_site(name: &str) -> std::path::PathBuf {
    let site = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&site);
    for file in SITE_FILES {
        let path = site.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"contenuto").unwrap();
    }
    site
}

#[test]
fn a_complete_site_passes() {
    let site = fresh_site("sito-completo");
    assert!(missing_site_files(&site).is_empty());
}

#[test]
fn missing_files_are_reported() {
    let site = fresh_site("sito-senza-css");
    std::fs::remove_file(site.join("pkg/yggdrasil.css")).unwrap();
    assert_eq!(missing_site_files(&site), vec!["pkg/yggdrasil.css"]);
}

#[test]
fn empty_wasm_js_and_css_are_reported() {
    for file in [
        "pkg/yggdrasil.wasm",
        "pkg/yggdrasil.js",
        "pkg/yggdrasil.css",
    ] {
        let site = fresh_site(&format!("sito-vuoto-{}", file.replace('/', "-")));
        std::fs::write(site.join(file), b"").unwrap();
        assert_eq!(missing_site_files(&site), vec![file], "{file}");
    }
}

/// Gli script di sonner (`/app_components/`) fanno parte del sito: senza,
/// i toast non funzionano.
#[test]
fn missing_sonner_scripts_are_reported() {
    let site = fresh_site("sito-senza-sonner");
    for file in [
        "app_components/lazy_load_sonner.js",
        "app_components/sonner.js",
    ] {
        std::fs::remove_file(site.join(file)).unwrap();
    }
    assert_eq!(
        missing_site_files(&site),
        vec![
            "app_components/lazy_load_sonner.js",
            "app_components/sonner.js"
        ]
    );
}
