//! Snom: tbook e minibrowser (spec §7.4, vincoli 6-10 del Task 1, esempi
//! `tests/fixtures/directory/snom-*.xml`).

use std::fmt::Write;

use super::{RenderCtx, XML, file, kind_label, ordered, query_value, rows, text};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::store::Built;
use crate::provisioning::directory::{DirectoryList, NumberKind, SNOM_PAGE};

const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
/// Segnaposto della maschera di ricerca (`InputToken`).
pub const INPUT_TOKEN: &str = "__X__";

fn number_type(kind: NumberKind) -> &'static str {
    match kind {
        NumberKind::Interno | NumberKind::Ufficio | NumberKind::Altro => "business",
        NumberKind::Cellulare => "mobile",
        NumberKind::Casa => "home",
        NumberKind::Fax => "fax",
    }
}

/// `<tbook complete="true">` con i tre elenchi uniti: una voce `item` per
/// numero, il tipo nel nome quando il contatto ne ha più d'uno.
pub fn tbook(built: &Built) -> GeneratedFile {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<settings>\n");
    out.push_str("  <tbook complete=\"true\">\n");
    let mut index = 0usize;
    for entry in &built.entries {
        for number in &entry.numbers {
            let name = if entry.numbers.len() > 1 {
                format!("{} ({})", entry.name, kind_label(number.kind))
            } else {
                entry.name.clone()
            };
            let _ = writeln!(
                out,
                "    <item context=\"active\" type=\"none\" fav=\"false\" mod=\"false\" index=\"{index}\">"
            );
            out.push_str("      <first_name></first_name>\n");
            let _ = writeln!(out, "      <last_name>{}</last_name>", text(&name));
            let _ = writeln!(out, "      <number>{}</number>", text(&number.dial));
            let _ = writeln!(
                out,
                "      <number_type>{}</number_type>",
                number_type(number.kind)
            );
            out.push_str("    </item>\n");
            index += 1;
        }
    }
    out.push_str("  </tbook>\n</settings>\n");
    file(out, XML)
}

fn menu_item(out: &mut String, name: &str, url: &str) {
    let _ = writeln!(out, "  <MenuItem name=\"{}\">", text(name));
    let _ = writeln!(out, "    <URL>{}</URL>", text(url));
    out.push_str("  </MenuItem>\n");
}

/// `SnomIPPhoneMenu` con gli elenchi presenti e la ricerca nella rubrica.
pub fn menu(ctx: &RenderCtx) -> GeneratedFile {
    let mut out = format!("{DECL}<SnomIPPhoneMenu>\n  <Title>Rubrica</Title>\n");
    let lists = ordered(&ctx.lists);
    for list in &lists {
        menu_item(
            &mut out,
            list.title(),
            &format!("{}/snom-dir-{}.xml", ctx.dir_url, list.as_str()),
        );
    }
    if lists.contains(&DirectoryList::Rubrica) {
        menu_item(
            &mut out,
            "Cerca nella rubrica",
            &format!("{}/snom-search-rubrica.xml", ctx.dir_url),
        );
    }
    out.push_str("</SnomIPPhoneMenu>\n");
    file(out, XML)
}

/// `SnomIPPhoneDirectory` di una pagina di un elenco: 20 righe, una per
/// numero, e «Avanti» se ce ne sono altre (con `q` ripetuto).
pub fn directory(list: DirectoryList, built: &Built, ctx: &RenderCtx) -> GeneratedFile {
    let mut out = format!(
        "{DECL}<SnomIPPhoneDirectory>\n  <Title>{}</Title>\n",
        text(list.title())
    );
    let all = rows(&built.entries);
    let start = usize::from(ctx.query.page).saturating_mul(SNOM_PAGE);
    for (name, number) in all.iter().skip(start).take(SNOM_PAGE) {
        out.push_str("  <DirectoryEntry>\n");
        let _ = writeln!(out, "    <Name>{}</Name>", text(name));
        let _ = writeln!(out, "    <Telephone>{}</Telephone>", text(&number.dial));
        out.push_str("  </DirectoryEntry>\n");
    }
    if all.len() > start.saturating_add(SNOM_PAGE) {
        let q = ctx
            .query
            .q
            .as_deref()
            .filter(|q| !q.is_empty())
            .map(|q| format!("q={}&", query_value(q)))
            .unwrap_or_default();
        let url = format!(
            "{}/snom-dir-{}.xml?{q}page={}",
            ctx.dir_url,
            list.as_str(),
            u32::from(ctx.query.page) + 1
        );
        out.push_str("  <SoftKeyItem>\n    <Name>F4</Name>\n    <Label>Avanti</Label>\n");
        let _ = writeln!(out, "    <URL>{}</URL>", text(&url));
        out.push_str("  </SoftKeyItem>\n");
    }
    out.push_str("</SnomIPPhoneDirectory>\n");
    file(out, XML)
}

fn search_title(list: DirectoryList) -> &'static str {
    match list {
        DirectoryList::Interni => "Cerca negli interni",
        DirectoryList::Rubrica => "Cerca nella rubrica",
        DirectoryList::Personali => "Cerca nei miei contatti",
    }
}

/// `SnomIPPhoneInput` della ricerca in un elenco: `Url` con il segnaposto
/// `InputToken` (vincolo 6 del Task 1, non `QueryStringParam`).
pub fn search(list: DirectoryList, ctx: &RenderCtx) -> GeneratedFile {
    let mut out = format!(
        "{DECL}<SnomIPPhoneInput>\n  <Title>{}</Title>\n",
        search_title(list)
    );
    let url = format!(
        "{}/snom-dir-{}.xml?q={INPUT_TOKEN}",
        ctx.dir_url,
        list.as_str()
    );
    let _ = writeln!(out, "  <Url>{}</Url>", text(&url));
    out.push_str("  <InputItem>\n    <DisplayName>Nome o numero</DisplayName>\n");
    let _ = writeln!(out, "    <InputToken>{INPUT_TOKEN}</InputToken>");
    out.push_str("    <InputFlags>a</InputFlags>\n    <DefaultValue></DefaultValue>\n");
    out.push_str("  </InputItem>\n</SnomIPPhoneInput>\n");
    file(out, XML)
}
