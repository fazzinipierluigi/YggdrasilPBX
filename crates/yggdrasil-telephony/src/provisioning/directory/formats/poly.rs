//! `<directory><item_list>` di Poly (spec §7.7). Stub del Task 2.

use super::{XML, empty};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::store::Built;

pub fn render(built: &Built) -> GeneratedFile {
    let _ = built;
    empty(XML)
}
