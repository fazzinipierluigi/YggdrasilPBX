//! Provisioning della piattaforma: URL pubblico, host SIP e HTTP in chiaro.
//! La validazione resta in telephony (`PlatformProvisioningExt`).

use serde::{Deserialize, Serialize};

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformProvisioning {
    #[serde(default)]
    pub public_url: Option<String>,
    #[serde(default)]
    pub sip_host: Option<String>,
    #[serde(default)]
    pub allow_plain_http: bool,
}
