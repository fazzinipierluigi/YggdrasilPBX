//! Installazione della coppia validata in `<config_dir>/tls/` (spec §8.3).
//! Stub: Task 6.

use std::path::Path;

use super::pair::{ActiveCertInfo, SipTlsPair};

/// Scrive i file `sip-<short>.crt/.key`; restituisce l'impronta corta.
pub fn install(
    _config_dir: &Path,
    _pair: &SipTlsPair,
    _info: &ActiveCertInfo,
) -> std::io::Result<String> {
    Err(std::io::Error::other(
        "installazione non ancora implementata",
    ))
}
