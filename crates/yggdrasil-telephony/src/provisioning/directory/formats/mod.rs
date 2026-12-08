//! Formati della directory per produttore (spec §7.3-7.8): funzioni pure
//! dagli elenchi costruiti al corpo del file.
//!

pub mod fanvil;
pub mod grandstream;
pub mod json;
pub mod poly;
pub mod snom;
pub mod yealink;

use super::store::Built;
use super::{
    DialNumber, DirectoryEntry, DirectoryFormat, DirectoryList, DirectoryQuery, NumberKind,
};
use crate::provisioning::{GeneratedFile, xml_escape};

/// Contesto del rendering: URL della directory del telefono
/// (`{public_url}/_prov/{token}/dir/{mac}`, per i collegamenti del
/// minibrowser), elenchi presenti e parametri della richiesta.
#[derive(Clone)]
pub struct RenderCtx {
    pub dir_url: String,
    pub lists: Vec<DirectoryList>,
    pub query: DirectoryQuery,
}

// Mai il token nei log.
impl std::fmt::Debug for RenderCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderCtx")
            .field("dir_url", &crate::provisioning::mask_url(&self.dir_url))
            .field("lists", &self.lists)
            .field("query_page", &self.query.page)
            .field("query_list", &self.query.list)
            .finish()
    }
}

pub const XML: &str = "text/xml; charset=utf-8";
pub const JSON: &str = "application/json; charset=utf-8";

/// Il corpo del formato.
pub fn render(format: DirectoryFormat, built: &Built, ctx: &RenderCtx) -> GeneratedFile {
    match format {
        DirectoryFormat::YealinkList(list) => yealink::render(list, built),
        DirectoryFormat::SnomTbook => snom::tbook(built),
        DirectoryFormat::SnomMenu => snom::menu(ctx),
        DirectoryFormat::SnomDir(list) => snom::directory(list, built, ctx),
        DirectoryFormat::SnomSearch(list) => snom::search(list, ctx),
        DirectoryFormat::Grandstream => grandstream::render(built),
        DirectoryFormat::Fanvil => fanvil::render(built),
        DirectoryFormat::Poly => poly::render(built),
        DirectoryFormat::Json => json::render(built, ctx),
    }
}

/// Il corpo come file del tipo dato.
pub(crate) fn file(body: String, content_type: &'static str) -> GeneratedFile {
    GeneratedFile {
        body: body.into_bytes(),
        content_type,
    }
}

/// Testo XML: via i caratteri di controllo (non ammessi in XML 1.0), poi
/// l'escape di testo e attributi.
pub(crate) fn text(value: &str) -> String {
    let clean: String = value.chars().filter(|c| !c.is_control()).collect();
    xml_escape(&clean)
}

/// Nome del tipo sul telefono.
pub(crate) fn kind_label(kind: NumberKind) -> &'static str {
    match kind {
        NumberKind::Interno => "Interno",
        NumberKind::Ufficio => "Ufficio",
        NumberKind::Cellulare => "Cellulare",
        NumberKind::Casa => "Casa",
        NumberKind::Fax => "Fax",
        NumberKind::Altro => "Altro",
    }
}

/// Una riga per numero, con il tipo fra parentesi (minibrowser Snom).
pub(crate) fn rows(entries: &[DirectoryEntry]) -> Vec<(String, &DialNumber)> {
    entries
        .iter()
        .flat_map(|entry| {
            entry
                .numbers
                .iter()
                .map(move |n| (format!("{} ({})", entry.name, kind_label(n.kind)), n))
        })
        .collect()
}

/// Codifica percentuale di un valore della query (tutto tranne i caratteri
/// non riservati di RFC 3986).
pub(crate) fn query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Elenchi presenti nell'ordine del menu: interni, rubrica, personali.
pub(crate) fn ordered(lists: &[DirectoryList]) -> Vec<DirectoryList> {
    DirectoryList::ALL
        .into_iter()
        .filter(|list| lists.contains(list))
        .collect()
}
