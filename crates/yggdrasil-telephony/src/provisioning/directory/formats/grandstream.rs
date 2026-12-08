//! Grandstream `AddressBook` (spec §7.5, vincolo 11 del Task 1, esempio
//! `tests/fixtures/directory/grandstream.xml`): un `Contact` per voce con i
//! suoi numeri, gruppi per elenco, `accountindex` 0 (account 1).

use std::fmt::Write;

use super::{XML, file, text};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::store::Built;
use crate::provisioning::directory::{DirectoryList, NumberKind};

/// Id del gruppo: interni, personali, rubrica (ordine del file unito).
fn group(list: DirectoryList) -> u8 {
    match list {
        DirectoryList::Interni => 1,
        DirectoryList::Personali => 2,
        DirectoryList::Rubrica => 3,
    }
}

fn phone_type(kind: NumberKind) -> &'static str {
    match kind {
        NumberKind::Interno | NumberKind::Ufficio => "Work",
        NumberKind::Cellulare => "Mobile",
        NumberKind::Casa => "Home",
        NumberKind::Fax => "Fax",
        NumberKind::Altro => "Other",
    }
}

pub fn render(built: &Built) -> GeneratedFile {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<AddressBook>\n  <version>1</version>\n",
    );
    for list in [
        DirectoryList::Interni,
        DirectoryList::Personali,
        DirectoryList::Rubrica,
    ] {
        if built.entries.iter().any(|e| e.list == list) {
            let _ = writeln!(
                out,
                "  <pbgroup><id>{}</id><name>{}</name></pbgroup>",
                group(list),
                text(list.title())
            );
        }
    }
    for entry in &built.entries {
        // Senza nome e cognome separati, il nome intero in FirstName.
        let (first, last) = if entry.first_name.is_empty() && entry.last_name.is_empty() {
            (entry.name.as_str(), "")
        } else {
            (entry.first_name.as_str(), entry.last_name.as_str())
        };
        out.push_str("  <Contact>\n");
        let _ = writeln!(out, "    <FirstName>{}</FirstName>", text(first));
        let _ = writeln!(out, "    <LastName>{}</LastName>", text(last));
        for number in &entry.numbers {
            let _ = writeln!(
                out,
                "    <Phone type=\"{}\"><phonenumber>{}</phonenumber><accountindex>0</accountindex></Phone>",
                phone_type(number.kind),
                text(&number.dial)
            );
        }
        let _ = writeln!(out, "    <Group>{}</Group>", group(entry.list));
        out.push_str("  </Contact>\n");
    }
    out.push_str("</AddressBook>\n");
    file(out, XML)
}
