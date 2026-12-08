//! `YealinkIPPhoneDirectory`, un file per elenco (spec §7.3, esempio
//! `tests/fixtures/directory/yealink.xml`): una `DirectoryEntry` per voce,
//! un `Telephone` con `label` per numero.

use std::fmt::Write;

use super::{XML, file, kind_label, text};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::DirectoryList;
use crate::provisioning::directory::store::Built;

pub fn render(list: DirectoryList, built: &Built) -> GeneratedFile {
    let mut out =
        String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<YealinkIPPhoneDirectory>\n");
    let _ = writeln!(out, "  <Title>{}</Title>", text(list.title()));
    for entry in &built.entries {
        out.push_str("  <DirectoryEntry>\n");
        let _ = writeln!(out, "    <Name>{}</Name>", text(&entry.name));
        for number in &entry.numbers {
            let _ = writeln!(
                out,
                "    <Telephone label=\"{}\">{}</Telephone>",
                kind_label(number.kind),
                text(&number.dial)
            );
        }
        out.push_str("  </DirectoryEntry>\n");
    }
    out.push_str("</YealinkIPPhoneDirectory>\n");
    file(out, XML)
}
