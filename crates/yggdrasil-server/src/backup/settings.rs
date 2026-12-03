//! Impostazioni e stato dei backup: documento `platform_config`,
//! `_id: "backup"` (§6.1 della spec).

use mongodb::Database;
use mongodb::bson::{Document, doc};
use serde::{Deserialize, Serialize};

/// `_id` del documento di `platform_config` con impostazioni e stato.
pub const SETTINGS_ID: &str = "backup";
/// Collezione delle impostazioni di piattaforma.
const PLATFORM_CONFIG: &str = "platform_config";
/// Limiti di `conserva`.
pub const KEEP_MIN: u32 = 1;
pub const KEEP_MAX: u32 = 90;

/// Impostazioni modificabili dagli amministratori.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupSettings {
    /// Backup pianificato ogni giorno (spento di default: i backup interni
    /// sono opzionali).
    pub pianificato: bool,
    /// Ora locale del server, `HH:MM`.
    pub ora: String,
    /// Backup pianificati da tenere (1-90).
    pub conserva: u32,
    /// Messaggi delle segreterie nel backup.
    pub includi_segreterie: bool,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            pianificato: false,
            ora: "02:30".to_string(),
            conserva: 7,
            includi_segreterie: true,
        }
    }
}

/// Impostazione fuori dai limiti, con il campo responsabile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    #[error("l'ora deve essere nella forma HH:MM, da 00:00 a 23:59")]
    Ora,
    #[error("i backup da conservare vanno da {KEEP_MIN} a {KEEP_MAX}")]
    Conserva,
}

impl SettingsError {
    /// Campo JSON che ha causato l'errore.
    pub fn field(&self) -> &'static str {
        match self {
            SettingsError::Ora => "ora",
            SettingsError::Conserva => "conserva",
        }
    }
}

/// Legge `HH:MM` (due cifre ciascuno) come ora civile.
pub fn parse_ora(text: &str) -> Option<jiff::civil::Time> {
    let bytes = text.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return None;
    }
    let digits = |a: u8, b: u8| -> Option<i8> {
        (a.is_ascii_digit() && b.is_ascii_digit()).then(|| ((a - b'0') * 10 + (b - b'0')) as i8)
    };
    let hour = digits(bytes[0], bytes[1])?;
    let minute = digits(bytes[3], bytes[4])?;
    jiff::civil::Time::new(hour, minute, 0, 0).ok()
}

impl BackupSettings {
    /// Controlla i limiti del §6.1.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if parse_ora(&self.ora).is_none() {
            return Err(SettingsError::Ora);
        }
        if !(KEEP_MIN..=KEEP_MAX).contains(&self.conserva) {
            return Err(SettingsError::Conserva);
        }
        Ok(())
    }

    /// L'ora del backup pianificato, se valida.
    pub fn time(&self) -> Option<jiff::civil::Time> {
        parse_ora(&self.ora)
    }
}

/// Esito di un backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    /// Inizio del backup.
    pub at: jiff::Timestamp,
    pub riuscito: bool,
    pub durata_ms: u64,
    pub dimensione: Option<u64>,
    /// Nome del file, se scritto.
    pub file: Option<String>,
    /// Messaggio d'errore, senza segreti.
    pub errore: Option<String>,
}

/// Stato scritto dal servizio, non modificabile dalle impostazioni.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupState {
    /// Un amministratore ha confermato di aver salvato la chiave di recupero.
    pub chiave_salvata: bool,
    pub ultimo_esito: Option<Outcome>,
}

/// Errori di lettura o scrittura delle impostazioni.
#[derive(Debug, thiserror::Error)]
pub enum SettingsStoreError {
    #[error("errore di MongoDB: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("impostazioni non valide: {0}")]
    Invalid(#[from] SettingsError),
    #[error("documento delle impostazioni illeggibile: {0}")]
    Format(String),
}

/// Legge impostazioni e stato; i campi assenti hanno i valori predefiniti.
pub async fn load(control: &Database) -> Result<(BackupSettings, BackupState), SettingsStoreError> {
    let Some(document) = control
        .collection::<Document>(PLATFORM_CONFIG)
        .find_one(doc! { "_id": SETTINGS_ID })
        .await?
    else {
        return Ok((BackupSettings::default(), BackupState::default()));
    };
    let settings: BackupSettings = mongodb::bson::from_document(document.clone())
        .map_err(|e| SettingsStoreError::Format(e.to_string()))?;
    let state: BackupState = mongodb::bson::from_document(document)
        .map_err(|e| SettingsStoreError::Format(e.to_string()))?;
    Ok((settings, state))
}

/// Salva le impostazioni (dopo `validate`), lasciando lo stato com'è.
pub async fn save_settings(
    control: &Database,
    settings: &BackupSettings,
) -> Result<(), SettingsStoreError> {
    settings.validate()?;
    let fields = mongodb::bson::to_document(settings)
        .map_err(|e| SettingsStoreError::Format(e.to_string()))?;
    set_fields(control, fields).await
}

/// Segna se la chiave di recupero risulta salvata.
pub async fn set_key_saved(control: &Database, saved: bool) -> Result<(), SettingsStoreError> {
    set_fields(control, doc! { "chiave_salvata": saved }).await
}

/// Registra l'esito dell'ultimo backup.
pub async fn record_outcome(
    control: &Database,
    outcome: &Outcome,
) -> Result<(), SettingsStoreError> {
    let value =
        mongodb::bson::to_bson(outcome).map_err(|e| SettingsStoreError::Format(e.to_string()))?;
    set_fields(control, doc! { "ultimo_esito": value }).await
}

async fn set_fields(control: &Database, fields: Document) -> Result<(), SettingsStoreError> {
    control
        .collection::<Document>(PLATFORM_CONFIG)
        .update_one(doc! { "_id": SETTINGS_ID }, doc! { "$set": fields })
        .upsert(true)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_default_and_limits() {
        let default = BackupSettings::default();
        assert!(!default.pianificato);
        assert_eq!(default.ora, "02:30");
        assert_eq!(default.conserva, 7);
        assert!(default.includi_segreterie);
        assert_eq!(default.validate(), Ok(()));

        let with = |ora: &str, conserva: u32| BackupSettings {
            ora: ora.to_string(),
            conserva,
            ..BackupSettings::default()
        };
        assert_eq!(with("02:30", 0).validate(), Err(SettingsError::Conserva));
        assert_eq!(with("02:30", 91).validate(), Err(SettingsError::Conserva));
        assert_eq!(with("02:30", 1).validate(), Ok(()));
        assert_eq!(with("02:30", 90).validate(), Ok(()));
        assert_eq!(with("24:00", 7).validate(), Err(SettingsError::Ora));
        assert_eq!(with("2:3", 7).validate(), Err(SettingsError::Ora));
        assert_eq!(with("12:60", 7).validate(), Err(SettingsError::Ora));
        assert_eq!(with("1a:00", 7).validate(), Err(SettingsError::Ora));
        assert_eq!(with("00:00", 7).validate(), Ok(()));
        assert_eq!(with("23:59", 7).validate(), Ok(()));
        assert_eq!(SettingsError::Ora.field(), "ora");
        assert_eq!(SettingsError::Conserva.field(), "conserva");
    }

    #[test]
    fn missing_fields_take_the_defaults() {
        let settings: BackupSettings =
            mongodb::bson::from_document(doc! { "_id": "backup", "conserva": 3 }).unwrap();
        assert_eq!(settings.conserva, 3);
        assert_eq!(settings.ora, "02:30");
        let state: BackupState =
            mongodb::bson::from_document(doc! { "_id": "backup", "conserva": 3 }).unwrap();
        assert_eq!(state, BackupState::default());
    }
}
