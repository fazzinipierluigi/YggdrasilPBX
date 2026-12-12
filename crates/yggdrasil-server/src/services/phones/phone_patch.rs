//! `PATCH` del telefono (spec 8a §8 e §24): `PhonePatch` e `phones::patch`.

use super::{
    ExtraLine, PhoneDetail, PhoneInput, PhoneOverrides, Transport, Vendor, find, path_mac, update,
};
use crate::services::ServiceError;
use crate::tenant::{AppState, TenantContext};

/// Modifica parziale di un telefono (v1, spec 8a §8): un campo assente resta
/// com'è, `Some(None)` toglie dove ammesso (`extension`, `label`); le liste e
/// gli override si sostituiscono interi. Il MAC non cambia e non è qui.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PhonePatch {
    pub vendor: Option<Vendor>,
    pub model: Option<String>,
    pub extension: Option<Option<String>>,
    pub transport: Option<Transport>,
    pub label: Option<Option<String>>,
    pub extra_lines: Option<Vec<ExtraLine>>,
    pub expansion_modules: Option<u8>,
    pub overrides: Option<PhoneOverrides>,
}

impl PhonePatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Modifica parziale del telefono `mac` (v1, spec 8a §8 e §24): legge il
/// telefono, applica i soli campi presenti in un [`PhoneInput`] intero e
/// passa da [`update`], che valida tutto prima di scrivere (un campo solo
/// sbagliato non cambia nulla), controlla il SIP sicuro, scrive una volta e
/// registra `phone.update` una volta. `NotFound` se il telefono non c'è (o il
/// MAC non è valido).
pub async fn patch(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    mac: &str,
    patch: PhonePatch,
) -> Result<PhoneDetail, ServiceError> {
    let mac = path_mac(mac)?;
    let saved = find(tenant, &mac).await?;
    let input = PhoneInput {
        mac: mac.display(),
        vendor: patch.vendor.unwrap_or(saved.vendor),
        model: patch.model.unwrap_or(saved.model),
        extension: patch.extension.unwrap_or(saved.extension),
        transport: patch.transport.unwrap_or(saved.transport),
        label: patch.label.unwrap_or(saved.label),
        extra_lines: Some(patch.extra_lines.unwrap_or(saved.extra_lines)),
        expansion_modules: Some(patch.expansion_modules.unwrap_or(saved.expansion_modules)),
        overrides: Some(patch.overrides.unwrap_or(saved.overrides)),
    };
    update(state, tenant, user, &mac.display(), input).await
}
