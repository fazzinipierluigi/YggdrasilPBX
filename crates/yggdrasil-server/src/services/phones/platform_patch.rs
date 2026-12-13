//! `PATCH` del provisioning di piattaforma (spec 8a §15 e §24):
//! `PlatformPatch` e `phones::patch_platform`. Il Task 1 fissa la struttura,
//! il Task 4 scrive il servizio.

use super::{platform, save_platform};
use crate::services::ServiceError;
use crate::services::security::PlatformCtx;
use crate::tenant::AppState;
use yggdrasil_telephony::provisioning::PlatformProvisioning;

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

/// Modifica parziale del provisioning di piattaforma (v1, spec 8a §15 e §24):
/// legge le impostazioni, applica i soli campi presenti e passa da
/// [`save_platform`], che valida tutto (un campo solo sbagliato non cambia
/// nulla) e scrive una sola voce `provisioning.settings.set` con i campi
/// cambiati. Restituisce le impostazioni salvate.
pub async fn patch_platform(
    state: &AppState,
    ctx: &PlatformCtx,
    patch: PlatformPatch,
) -> Result<PlatformProvisioning, ServiceError> {
    let current = platform(state).await?;
    let merged = PlatformProvisioning {
        public_url: patch.public_url.unwrap_or(current.public_url),
        sip_host: patch.sip_host.unwrap_or(current.sip_host),
        allow_plain_http: patch.allow_plain_http.unwrap_or(current.allow_plain_http),
    };
    save_platform(state, ctx, merged).await?;
    platform(state).await
}
