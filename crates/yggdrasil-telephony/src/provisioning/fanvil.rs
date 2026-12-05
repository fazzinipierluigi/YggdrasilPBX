//! File di provisioning Fanvil: segnaposto, il generatore vero arriva con il Task 8.

use super::{CommonProfile, GeneratedFile, ModelInfo, PhoneProfile};

const CONTENT_TYPE: &str = "application/xml; charset=utf-8";

fn empty() -> GeneratedFile {
    GeneratedFile {
        body: Vec::new(),
        content_type: CONTENT_TYPE,
    }
}

/// File `<mac>.cfg` (XML `sysConf`, Task 1 vincolo 4): conterrà le password SIP delle linee.
pub fn mac_file(_profile: &PhoneProfile) -> GeneratedFile {
    empty()
}

/// File comune del modello: nessun account, nessun segreto.
pub fn common_file(_model: &'static ModelInfo, _common: &CommonProfile) -> GeneratedFile {
    empty()
}
