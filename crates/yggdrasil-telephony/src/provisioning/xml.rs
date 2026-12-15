//! Escape XML condiviso dai file dei produttori e dalle rubriche.

/// Escape XML di testo e attributi.
pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_escaped(&mut out, c);
    }
    out
}

/// Testo di un elemento o valore di un attributo: via i caratteri di
/// controllo (non ammessi in XML 1.0) e l'escape, in una passata.
pub fn xml_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().filter(|c| !c.is_control()) {
        push_escaped(&mut out, c);
    }
    out
}

fn push_escaped(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&apos;"),
        c => out.push(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_text_filters_and_escapes() {
        assert_eq!(xml_text("a\u{7}<b>\n&'\""), "a&lt;b&gt;&amp;&apos;&quot;");
        assert_eq!(xml_escape("a\n<"), "a\n&lt;");
    }
}
