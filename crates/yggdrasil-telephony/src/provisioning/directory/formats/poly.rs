//! Poly `<mac>-directory.xml` (spec §7.7, vincolo 15 del Task 1, esempio
//! `tests/fixtures/directory/poly.xml`): una `item` per numero, `ct`
//! obbligatorio e unico (un numero già scritto non si ripete).

use std::collections::HashSet;
use std::fmt::Write;

use super::{XML, file, text};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::store::Built;

pub fn render(built: &Built) -> GeneratedFile {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<directory>\n  <item_list>\n",
    );
    let mut seen = HashSet::new();
    for entry in &built.entries {
        // Interni e voci senza nome e cognome separati: il nome in `fn`.
        let (first, last) = if entry.first_name.is_empty() && entry.last_name.is_empty() {
            (entry.name.as_str(), "")
        } else {
            (entry.first_name.as_str(), entry.last_name.as_str())
        };
        for number in &entry.numbers {
            if !seen.insert(number.dial.as_str()) {
                continue;
            }
            out.push_str("    <item>\n");
            let _ = writeln!(out, "      <ln>{}</ln>", text(last));
            let _ = writeln!(out, "      <fn>{}</fn>", text(first));
            let _ = writeln!(out, "      <ct>{}</ct>", text(&number.dial));
            out.push_str("      <sd></sd>\n      <rt>0</rt>\n      <dc/>\n");
            out.push_str("      <ad>0</ad>\n      <ar>0</ar>\n      <bw>0</bw>\n      <bb>0</bb>\n      <up>0</up>\n");
            out.push_str("    </item>\n");
        }
    }
    out.push_str("  </item_list>\n</directory>\n");
    file(out, XML)
}
