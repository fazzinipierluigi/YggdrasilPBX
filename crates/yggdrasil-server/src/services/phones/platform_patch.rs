//! `PATCH` del provisioning di piattaforma (spec 8a §15 e §24):
//! `PlatformPatch` e `phones::patch_platform`. Il Task 1 fissa la struttura,
//! il Task 4 scrive il servizio.

/// Modifica parziale del provisioning di piattaforma (v1, spec 8a §15): un
/// campo assente resta com'è, `Some(None)` toglie `public_url` e `sip_host`
/// (oggi il `PUT` mette `allow_plain_http` a `false` e toglie gli URL
/// assenti).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlatformPatch {
    pub public_url: Option<Option<String>>,
    pub sip_host: Option<Option<String>>,
    pub allow_plain_http: Option<bool>,
}

impl PlatformPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
