//! Formati della directory per produttore (spec §7.3-7.8): funzioni pure
//! dagli elenchi costruiti al corpo del file.
//!
//! Task 2: firme; i corpi li scrive il Task 4.

pub mod fanvil;
pub mod grandstream;
pub mod json;
pub mod poly;
pub mod snom;
pub mod yealink;

use super::store::Built;
use super::{DirectoryFormat, DirectoryList, DirectoryQuery};
use crate::provisioning::GeneratedFile;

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

/// Corpo vuoto del tipo dato (stub del Task 2).
pub(crate) fn empty(content_type: &'static str) -> GeneratedFile {
    GeneratedFile {
        body: Vec::new(),
        content_type,
    }
}
