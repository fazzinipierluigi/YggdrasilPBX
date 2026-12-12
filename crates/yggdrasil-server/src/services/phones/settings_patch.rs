//! `PATCH` delle impostazioni del provisioning e della directory (spec 8a
//! §10, §11 e §24): `SettingsPatch`, `DirectorySettingsPatch`,
//! `phones::patch_settings` e `phones::patch_directory_settings`. Il Task 1
//! fissa le strutture, il Task 3 scrive i servizi.

use super::{ProvLanguage, Ringtone, TimeFormat};

/// Modifica parziale delle impostazioni del provisioning del tenant (v1,
/// spec 8a §10): un campo assente resta com'è; `Some(None)` torna al valore
/// del livello sopra (`sip_host`: quello della piattaforma; `timezone`: il
/// fuso del tenant; `time_format`: il file non lo scrive). `networks` si
/// sostituisce intera.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsPatch {
    pub sip_host: Option<Option<String>>,
    pub resync_min: Option<u32>,
    pub language: Option<ProvLanguage>,
    pub networks: Option<Vec<String>>,
    pub timezone: Option<Option<String>>,
    pub time_format: Option<Option<TimeFormat>>,
    pub ringtone: Option<Ringtone>,
}

impl SettingsPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Modifica parziale delle impostazioni della directory per i telefoni (v1,
/// spec 8a §11): un campo assente resta com'è (oggi il `PUT` lo riporta al
/// predefinito).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirectorySettingsPatch {
    pub enabled: Option<bool>,
    pub extensions: Option<bool>,
    pub shared: Option<bool>,
    pub personal: Option<bool>,
    pub max_entries: Option<u32>,
    pub refresh_min: Option<u32>,
    pub outside_prefix: Option<String>,
}

impl DirectorySettingsPatch {
    /// Nessun campo da cambiare.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
