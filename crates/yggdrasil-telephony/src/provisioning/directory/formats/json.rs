//! JSON generico (spec §7.8). Stub del Task 2.

use super::{JSON, RenderCtx, empty};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::store::Built;

pub fn render(built: &Built, ctx: &RenderCtx) -> GeneratedFile {
    let _ = (built, ctx);
    empty(JSON)
}
