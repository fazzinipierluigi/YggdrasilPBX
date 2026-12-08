//! Fanvil `FanvilIPPhoneDirectory` (spec §7.6, vincolo 13 del Task 1, esempio
//! `tests/fixtures/directory/fanvil.xml`): `Telephone`, `Mobile` e `Other`
//! per voce; i numeri in più vanno in voci con lo stesso nome.

use std::fmt::Write;

use super::{XML, file, text};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::store::Built;
use crate::provisioning::directory::{DialNumber, NumberKind};

/// Distribuisce i numeri nei tre posti della voce, nell'ordine: il primo
/// cellulare in `Mobile`, il primo degli altri in `Telephone`, il resto in
/// `Other`; ciò che avanza riempie la voce seguente.
fn slots(numbers: &[DialNumber]) -> Vec<[Option<&DialNumber>; 3]> {
    let mut left: Vec<&DialNumber> = numbers.iter().collect();
    let mut out = Vec::new();
    while !left.is_empty() {
        let mut take = |mobile: bool| {
            left.iter()
                .position(|n| (n.kind == NumberKind::Cellulare) == mobile)
                .map(|at| left.remove(at))
        };
        let telephone = take(false);
        let mobile = take(true);
        let other = if left.is_empty() {
            None
        } else {
            Some(left.remove(0))
        };
        out.push([telephone, mobile, other]);
    }
    out
}

pub fn render(built: &Built) -> GeneratedFile {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<FanvilIPPhoneDirectory>\n  <Title>Rubrica</Title>\n",
    );
    for entry in &built.entries {
        for [telephone, mobile, other] in slots(&entry.numbers) {
            out.push_str("  <DirectoryEntry>\n");
            let _ = writeln!(out, "    <Name>{}</Name>", text(&entry.name));
            for (element, number) in [
                ("Telephone", telephone),
                ("Mobile", mobile),
                ("Other", other),
            ] {
                if let Some(number) = number {
                    let _ = writeln!(out, "    <{element}>{}</{element}>", text(&number.dial));
                }
            }
            out.push_str("  </DirectoryEntry>\n");
        }
    }
    out.push_str("</FanvilIPPhoneDirectory>\n");
    file(out, XML)
}
