//! `YealinkIPPhoneDirectory`, un file per elenco (spec §7.3). Stub del Task 2.

use super::{XML, empty};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::DirectoryList;
use crate::provisioning::directory::store::Built;

pub fn render(list: DirectoryList, built: &Built) -> GeneratedFile {
    let _ = (list, built);
    empty(XML)
}
