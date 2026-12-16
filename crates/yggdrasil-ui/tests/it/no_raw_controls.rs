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

/// Ogni `.rs` sotto `dir`, sottocartelle comprese, in ordine.
pub(crate) fn rs_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
    {
        let path = entry.expect("voce della cartella").path();
        if path.is_dir() {
            files.extend(rs_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}

/// File controllati: ogni `.rs` di `src/pages/` (sottocartelle comprese) più
/// i file della shell.
pub(crate) fn sources() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = rs_files(&root.join("pages"));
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
    if line.contains("<audio") {
        return Some("<audio");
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
        "<audio controls>",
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

/// Una pagina in una sottocartella di `src/pages/` è controllata anche lei.
#[test]
fn the_guard_scans_subfolders() {
    let dir = std::env::temp_dir().join(format!("yggdrasil-guard-{}", std::process::id()));
    let nested = dir.join("sezione").join("interna");
    std::fs::create_dir_all(&nested).expect("cartelle di prova");
    std::fs::write(dir.join("a.rs"), "").expect("a.rs");
    std::fs::write(nested.join("b.rs"), "").expect("b.rs");
    std::fs::write(nested.join("note.txt"), "").expect("note.txt");
    let found = rs_files(&dir);
    std::fs::remove_dir_all(&dir).expect("pulizia");
    assert_eq!(
        found,
        vec![dir.join("a.rs"), nested.join("b.rs")],
        "{found:?}"
    );
}

/// Le pagine dei file personalizzati e dei firmware (Fase 3, pezzo 3)
/// esistono e sono fra i file controllati.
#[test]
fn phone_files_and_firmware_pages_are_scanned() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("pages");
    let scanned = sources();
    for page in ["phone_files.rs", "firmware.rs"] {
        let path = root.join(page);
        assert!(path.is_file(), "{} assente", path.display());
        assert!(
            scanned.contains(&path),
            "{} non controllata",
            path.display()
        );
    }
}

/// La scheda «TFTP» e la Card «Rete locale» stanno in pagine controllate e
/// la guida DHCP usa il componente `Table` del registro, non un `<table>`.
#[test]
fn tftp_and_lan_card_pages_are_scanned() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("pages");
    let scanned = sources();
    for page in ["provisioning.rs", "phones.rs"] {
        let path = root.join(page);
        assert!(
            scanned.contains(&path),
            "{} non controllata",
            path.display()
        );
    }
    let text = std::fs::read_to_string(root.join("phones.rs")).expect("phones.rs");
    assert!(text.contains("DHCP_GUIDE_TITLE") && text.contains("<Table"));
}
