//! Impostazioni del tenant (registro chiamate): un solo documento
//! `_id: "tenant"`.

use crate::cdr::country::is_known_country;
use crate::cdr::store::set_retention;
use crate::error::TelephonyError;
use mongodb::Database;
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

pub const SETTINGS_COLLECTION: &str = "tenant_settings";
const SETTINGS_ID: &str = "tenant";

/// Mesi di conservazione ammessi.
pub const RETENTION_RANGE: RangeInclusive<u8> = 1..=60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TenantSettings {
    pub cdr_retention_months: u8,
    pub mask_external_names: bool,
    /// ISO 3166-1 alpha-2 maiuscolo.
    pub default_country: String,
}

impl Default for TenantSettings {
    fn default() -> Self {
        Self {
            cdr_retention_months: 3,
            mask_external_names: true,
            default_country: "IT".to_string(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct StoredSettings {
    #[serde(rename = "_id")]
    id: String,
    #[serde(flatten)]
    settings: TenantSettings,
}

/// Impostazioni del tenant; i valori predefiniti se il documento manca.
pub async fn get_settings(db: &Database) -> Result<TenantSettings, TelephonyError> {
    let stored = db
        .collection::<StoredSettings>(SETTINGS_COLLECTION)
        .find_one(doc! { "_id": SETTINGS_ID })
        .await?;
    Ok(stored.map(|s| s.settings).unwrap_or_default())
}

/// Valida, salva e applica la nuova conservazione all'indice TTL.
pub async fn update_settings(
    db: &Database,
    settings: &TenantSettings,
) -> Result<(), TelephonyError> {
    if !RETENTION_RANGE.contains(&settings.cdr_retention_months) {
        return Err(TelephonyError::InvalidValue(format!(
            "conservazione fuori intervallo ({}-{} mesi)",
            RETENTION_RANGE.start(),
            RETENTION_RANGE.end()
        )));
    }
    if !is_known_country(&settings.default_country) {
        return Err(TelephonyError::InvalidValue(
            "Paese predefinito sconosciuto".to_string(),
        ));
    }
    let stored = StoredSettings {
        id: SETTINGS_ID.to_string(),
        settings: settings.clone(),
    };
    db.collection::<StoredSettings>(SETTINGS_COLLECTION)
        .replace_one(doc! { "_id": SETTINGS_ID }, &stored)
        .upsert(true)
        .await?;
    set_retention(db, settings.cdr_retention_months).await
}
