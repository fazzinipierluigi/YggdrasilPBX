//! JSON generico (spec §7.8, esempio `tests/fixtures/directory/json.json`):
//! pagine di 200 voci, nessun campo `email`, `notes` o id.

use serde::Serialize;

use super::{JSON, RenderCtx, file};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::store::Built;
use crate::provisioning::directory::{DirectoryEntry, JSON_PAGE, JsonList};

/// Versione dello schema: cresce solo con modifiche incompatibili.
pub const VERSION: u32 = 1;

#[derive(Serialize)]
struct Page<'a> {
    version: u32,
    list: JsonList,
    page: u16,
    page_size: usize,
    total: usize,
    truncated: bool,
    entries: &'a [DirectoryEntry],
}

pub fn render(built: &Built, ctx: &RenderCtx) -> GeneratedFile {
    let start = usize::from(ctx.query.page)
        .saturating_mul(JSON_PAGE)
        .min(built.entries.len());
    let end = start.saturating_add(JSON_PAGE).min(built.entries.len());
    let page = Page {
        version: VERSION,
        list: ctx.query.list,
        page: ctx.query.page,
        page_size: JSON_PAGE,
        total: built.entries.len(),
        truncated: built.truncated,
        entries: &built.entries[start..end],
    };
    // Tipi senza mappe né valori non serializzabili: l'errore non capita;
    // nel caso, un corpo vuoto valido.
    let body = serde_json::to_string(&page).unwrap_or_else(|_| "{}".into());
    file(body, JSON)
}
