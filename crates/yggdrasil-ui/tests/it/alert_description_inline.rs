//! Guardia sul contenuto di `AlertDescription`: nel registro rust-ui è un
//! `<p>` (`components/ui/alert.rs`), e un `<p>` HTML ammette solo contenuto
//! inline. Un blocco dentro (`<div>`, `<p>`, `<ul>`, un modulo…) fa chiudere
//! il paragrafo al parser del browser: il DOM non è più quello renderizzato
//! dal server e l'idratazione va in panic (`failed_to_cast_text_node`), con
//! la pagina che resta senza gestori client. Blocchi, elenchi e moduli vanno
//! accanto ad `AlertDescription`, dentro l'`Alert`.

use crate::no_raw_controls::sources;

/// Tag di blocco che un `<p>` non può contenere, più i componenti che ne
/// renderizzano uno alla radice.
const BLOCKS: &[&str] = &[
    "<div",
    "<p>",
    "<p ",
    "<ul",
    "<ol",
    "<li",
    "<dl",
    "<form",
    "<ActionForm",
    "<table",
    "<pre",
    "<section",
    "<h1",
    "<h2",
    "<h3",
    "<h4",
    "<h5",
    "<h6",
];

/// Per ogni `<AlertDescription …>…</AlertDescription>` di `text`, la riga
/// d'inizio (da 1) e il primo tag di blocco che contiene.
fn blocks_inside(text: &str) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    let mut rest = 0;
    while let Some(start) = text[rest..].find("<AlertDescription") {
        let start = rest + start;
        let Some(end) = text[start..].find("</AlertDescription>") else {
            break;
        };
        let inner = &text[start + "<AlertDescription".len()..start + end];
        if let Some(tag) = BLOCKS.iter().find(|tag| inner.contains(*tag)) {
            found.push((text[..start].matches('\n').count() + 1, *tag));
        }
        rest = start + end;
    }
    found
}

#[test]
fn detector_finds_blocks_and_accepts_inline_content() {
    let broken = "view! {\n<Alert>\n<AlertDescription>\n<div><p>{x}</p></div>\n</AlertDescription>\n</Alert>\n}";
    assert_eq!(blocks_inside(broken), vec![(3, "<div")]);
    let list = "<AlertDescription attr:role=\"status\"><ul>{items}</ul></AlertDescription>";
    assert_eq!(blocks_inside(list), vec![(1, "<ul")]);
    let inline = "<AlertDescription><strong>{t}</strong>\" \"<a href=x>{l}</a></AlertDescription>";
    assert!(blocks_inside(inline).is_empty());
}

#[test]
fn alert_description_holds_only_inline_content() {
    let mut found = Vec::new();
    for path in sources() {
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        for (line, tag) in blocks_inside(&text) {
            found.push(format!(
                "{}:{line}: {tag} dentro AlertDescription",
                path.display()
            ));
        }
    }
    assert!(
        found.is_empty(),
        "AlertDescription è un <p>: i blocchi vanno accanto, dentro l'Alert\n{}",
        found.join("\n")
    );
}
