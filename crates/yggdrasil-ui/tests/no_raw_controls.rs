//! Guardia sui controlli grezzi (spec §5): le pagine, la shell, l'app,
//! l'anteprima delle rotte e la radice della libreria non scrivono a mano
//! gli elementi che il registro rust-ui offre (`SelectNative`, Data Grid,
//! `Collapsible`, `Input`, `Checkbox`/`Switch`). Un'eccezione si dichiara
//! sulla stessa riga con `// rust-ui: assente nel registro (…)`.
//!
//! Le righe di solo commento (anche di documentazione) non sono codice: lì
//! si può nominare un elemento senza scriverlo.

use std::path::{Path, PathBuf};

/// Commento che giustifica un'eccezione, sulla stessa riga.
const EXCEPTION: &str = "// rust-ui: assente nel registro (";

/// File controllati: ogni `.rs` di `src/pages/` più i file della shell.
fn sources() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("pages"))
        .expect("src/pages")
        .map(|entry| entry.expect("voce di src/pages").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .collect();
    files.sort();
    for file in ["layout.rs", "app.rs", "route_preview.rs", "lib.rs"] {
        files.push(root.join(file));
    }
    files
}

/// Che cosa è grezzo in `line`, se lo è.
fn raw_control(line: &str) -> Option<&'static str> {
    let code = line.trim_start();
    if code.starts_with("//") || line.contains(EXCEPTION) {
        return None;
    }
    if line.contains("NATIVE_SELECT_CLASS") {
        return Some("NATIVE_SELECT_CLASS");
    }
    if line.contains("NATIVE_CHECKBOX_CLASS") {
        return Some("NATIVE_CHECKBOX_CLASS");
    }
    if line.contains("<select") {
        return Some("<select");
    }
    if line.contains("<table") {
        return Some("<table");
    }
    if line.contains("<details") {
        return Some("<details");
    }
    if line.contains("<input") && !line.contains("type=\"hidden\"") {
        return Some("<input senza type=\"hidden\"");
    }
    None
}

#[test]
fn no_raw_controls_in_pages() {
    let mut found = Vec::new();
    for path in sources() {
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        for (index, line) in text.lines().enumerate() {
            if let Some(what) = raw_control(line) {
                found.push(format!(
                    "{}:{}: {what}: {}",
                    path.display(),
                    index + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(
        found.is_empty(),
        "controlli grezzi (usa i componenti del registro o giustifica con `{EXCEPTION}…)` sulla stessa riga):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_guard_recognizes_raw_controls_and_exceptions() {
    for raw in [
        "<select name=\"x\">",
        "    <table class=\"w-full\">",
        "<details>",
        "<input type=\"text\" />",
        "<input",
        "class=NATIVE_SELECT_CLASS",
        "class=NATIVE_CHECKBOX_CLASS",
    ] {
        assert!(raw_control(raw).is_some(), "{raw}");
    }
    for allowed in [
        "<input type=\"hidden\" name=\"tenant\" />",
        "<table role=\"grid\"> // rust-ui: assente nel registro (motivo)",
        "/// Un `<select>` nativo",
        "    // <details> non serve",
        "<SelectNative id=\"field-trunk\">",
    ] {
        assert!(raw_control(allowed).is_none(), "{allowed}");
    }
}
