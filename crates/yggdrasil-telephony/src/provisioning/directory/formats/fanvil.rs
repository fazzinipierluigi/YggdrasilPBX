//! `FanvilIPPhoneDirectory` (spec §7.6). Stub del Task 2.

use super::{XML, empty};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::store::Built;

pub fn render(built: &Built) -> GeneratedFile {
    let _ = built;
    empty(XML)
}
