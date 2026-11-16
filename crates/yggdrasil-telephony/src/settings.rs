//! Impostazioni del tenant (registro chiamate, fuso orario, lingua dei
//! messaggi di sistema): un solo documento `_id: "tenant"`.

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

/// Vista del percorso del registro chiamate predefinita del tenant (quella
/// degli utenti che non ne hanno scelta una). Stessi valori salvati di
/// `yggdrasil_auth::PathView`, da cui questo crate non dipende.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DefaultPathView {
    /// Linea del tempo (predefinita).
    #[default]
    Timeline,
    /// Tabella dei passaggi.
    Table,
}

/// Lingua dei messaggi di sistema (core sounds di Asterisk) per le chiamate
/// del tenant: è il codice della cartella `sounds/{lingua}` del tarball di
/// Asterisk. Una lingua sconosciuta nel documento è un errore di lettura.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SystemLanguage {
    /// Italiano (predefinita).
    #[default]
    It,
    /// Inglese.
    En,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TenantSettings {
    pub cdr_retention_months: u8,
    pub mask_external_names: bool,
    /// ISO 3166-1 alpha-2 maiuscolo.
    pub default_country: String,
    /// Assente nei documenti salvati prima che esistesse: linea del tempo.
    #[serde(default)]
    pub cdr_default_path_view: DefaultPathView,
    /// Fuso orario IANA in cui si valutano gli orari. Assente nei documenti
    /// salvati prima che esistesse: [`DEFAULT_TIMEZONE`].
    #[serde(default = "default_timezone")]
    pub timezone: String,
    /// Assente nei documenti salvati prima che esistesse: italiano.
    #[serde(default)]
    pub language: SystemLanguage,
}

/// Fuso orario dei tenant esistenti e nuovi.
pub const DEFAULT_TIMEZONE: &str = "Europe/Rome";

fn default_timezone() -> String {
    DEFAULT_TIMEZONE.to_string()
}

impl Default for TenantSettings {
    fn default() -> Self {
        Self {
            cdr_retention_months: 3,
            mask_external_names: true,
            default_country: "IT".to_string(),
            cdr_default_path_view: DefaultPathView::Timeline,
            timezone: default_timezone(),
            language: SystemLanguage::It,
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

/// Nome IANA canonico del fuso (`europe/rome` diventa `Europe/Rome`):
/// la ricerca di `jiff` ignora le maiuscole, Asterisk no. Rifiuta i fusi
/// sconosciuti e quelli senza nome IANA (`Etc/Unknown`, fusi fissi).
pub fn canonical_timezone(name: &str) -> Result<String, TelephonyError> {
    jiff::tz::TimeZone::get(name)
        .ok()
        .and_then(|zone| zone.iana_name().map(str::to_string))
        .filter(|canonical| canonical != "Etc/Unknown")
        .ok_or_else(|| TelephonyError::InvalidValue(format!("fuso orario sconosciuto: '{name}'")))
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
    let timezone = canonical_timezone(&settings.timezone)?;
    let stored = StoredSettings {
        id: SETTINGS_ID.to_string(),
        settings: TenantSettings {
            timezone,
            ..settings.clone()
        },
    };
    db.collection::<StoredSettings>(SETTINGS_COLLECTION)
        .replace_one(doc! { "_id": SETTINGS_ID }, &stored)
        .upsert(true)
        .await?;
    set_retention(db, settings.cdr_retention_months).await
}
