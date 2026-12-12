//! `PATCH` del telefono (spec 8a §8 e §24): `PhonePatch` e `phones::patch`.
//! Il Task 1 fissa la struttura, il Task 2 scrive il servizio.

use super::{ExtraLine, PhoneOverrides, Transport, Vendor};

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
