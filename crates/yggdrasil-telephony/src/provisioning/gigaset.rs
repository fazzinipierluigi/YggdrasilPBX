//! File di provisioning Gigaset: segnaposto, il generatore vero arriva con il Task 10.

use super::{CommonProfile, GeneratedFile, ModelInfo, PhoneProfile};

const CONTENT_TYPE: &str = "application/xml; charset=utf-8";

fn empty() -> GeneratedFile {
    GeneratedFile {
        body: Vec::new(),
        content_type: CONTENT_TYPE,
    }
}

/// File `<MAC>.xml`: conterrà le password SIP dei portatili.
pub fn mac_file(_profile: &PhoneProfile) -> GeneratedFile {
    empty()
}

/// File comune del modello: nessun account, nessun segreto.
pub fn common_file(_model: &'static ModelInfo, _common: &CommonProfile) -> GeneratedFile {
    empty()
}
