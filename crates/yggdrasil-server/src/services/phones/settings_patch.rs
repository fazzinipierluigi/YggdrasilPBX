//! `PATCH` delle impostazioni del provisioning e della directory (spec 8a
//! §10, §11 e §24): `SettingsPatch`, `DirectorySettingsPatch`,
//! `phones::patch_settings` e `phones::patch_directory_settings`. Il Task 1
//! fissa le strutture, il Task 3 scrive i servizi.

use yggdrasil_telephony::provisioning::clear_time_format;

use super::{
    AppState, DirectorySettingsInput, DirectorySettingsView, ProvLanguage, ProvisioningView,
    Ringtone, ServiceError, SettingsInput, TenantContext, TimeFormat, internal,
    load_directory_settings, save_directory_settings, save_settings, settings, tenant_settings,
};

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

/// `PATCH` delle impostazioni del provisioning (v1, spec 8a §10): unisce la
/// modifica alle impostazioni salvate e salva tutto con [`save_settings`], che
/// valida prima di scrivere e scrive una voce `provisioning.settings`.
/// `sip_host: Some(None)` torna all'host della piattaforma, `timezone:
/// Some(None)` al fuso del tenant, `time_format: Some(None)` toglie il formato
/// dell'ora (il file non lo scrive).
pub async fn patch_settings(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    patch: SettingsPatch,
) -> Result<ProvisioningView, ServiceError> {
    let current = tenant_settings(state, tenant).await?;
    let input = SettingsInput {
        sip_host: match patch.sip_host {
            Some(sip_host) => sip_host,
            None => current.sip_host,
        },
        resync_min: patch.resync_min.unwrap_or(current.resync_min),
        language: patch.language.unwrap_or(current.language),
        networks: patch.networks.unwrap_or(current.networks),
        // Assente tiene il salvato; vuoto toglie il campo.
        timezone: patch.timezone.map(|timezone| timezone.unwrap_or_default()),
        time_format: patch.time_format.flatten(),
        ringtone: patch.ringtone,
    };
    let drop_time_format = matches!(patch.time_format, Some(None));
    let view = save_settings(state, tenant, user, input).await?;
    if !drop_time_format {
        return Ok(view);
    }
    // Validato e scritto (una voce d'audit): ora il formato dell'ora si toglie.
    clear_time_format(&tenant.db).await.map_err(internal)?;
    settings(state, tenant, true).await
}

/// `PATCH` delle impostazioni della directory (v1, spec 8a §11): unisce la
/// modifica a quelle salvate e salva con [`save_directory_settings`] (valida
/// prima di scrivere, una voce `provisioning.directory.set`).
pub async fn patch_directory_settings(
    state: &AppState,
    tenant: &TenantContext,
    user: &str,
    patch: DirectorySettingsPatch,
) -> Result<DirectorySettingsView, ServiceError> {
    let current = load_directory_settings(&tenant.db)
        .await
        .map_err(internal)?;
    let input = DirectorySettingsInput {
        enabled: patch.enabled.unwrap_or(current.enabled),
        extensions: patch.extensions.unwrap_or(current.extensions),
        shared: patch.shared.unwrap_or(current.shared),
        personal: patch.personal.unwrap_or(current.personal),
        max_entries: patch.max_entries.unwrap_or(current.max_entries),
        refresh_min: patch.refresh_min.unwrap_or(current.refresh_min),
        outside_prefix: patch.outside_prefix.unwrap_or(current.outside_prefix),
    };
    save_directory_settings(state, tenant, user, input).await
}
