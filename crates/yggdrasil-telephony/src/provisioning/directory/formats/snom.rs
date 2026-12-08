//! Snom: tbook e minibrowser (spec §7.4). Stub del Task 2.

use super::{RenderCtx, XML, empty};
use crate::provisioning::GeneratedFile;
use crate::provisioning::directory::DirectoryList;
use crate::provisioning::directory::store::Built;

/// `<tbook complete="true">` con i tre elenchi uniti.
pub fn tbook(built: &Built) -> GeneratedFile {
    let _ = built;
    empty(XML)
}

/// `SnomIPPhoneMenu` con gli elenchi presenti e la ricerca.
pub fn menu(ctx: &RenderCtx) -> GeneratedFile {
    let _ = ctx;
    empty(XML)
}

/// `SnomIPPhoneDirectory` di una pagina di un elenco.
pub fn directory(list: DirectoryList, built: &Built, ctx: &RenderCtx) -> GeneratedFile {
    let _ = (list, built, ctx);
    empty(XML)
}

/// `SnomIPPhoneInput` della ricerca in un elenco.
pub fn search(list: DirectoryList, ctx: &RenderCtx) -> GeneratedFile {
    let _ = (list, ctx);
    empty(XML)
}
