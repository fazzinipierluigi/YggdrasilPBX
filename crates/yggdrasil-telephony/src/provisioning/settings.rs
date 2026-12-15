//! Impostazioni dei telefoni: formato dell'ora, suoneria, override del
//! telefono e impostazioni effettive (spec §7.5, §7.6 e §8.4).

use serde::{Deserialize, Serialize};

use super::model::{ProvLanguage, ProvisioningSettings};
use crate::TelephonyError;

#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeFormat {
    H24,
    H12,
}

crate::wire_name::wire_names!(TimeFormat {
    H24 => "h24",
    H12 => "h12",
});

/// `Default`: il file non scrive la suoneria e il telefono tiene la sua.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ringtone {
    #[default]
    Default,
    Ring1,
    Ring2,
    Ring3,
    Ring4,
    Ring5,
}

crate::wire_name::wire_names!(Ringtone {
    Default => "default",
    Ring1 => "ring1",
    Ring2 => "ring2",
    Ring3 => "ring3",
    Ring4 => "ring4",
    Ring5 => "ring5",
});

/// Valori propri del telefono; ogni campo assente vuol dire «come il tenant».
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneOverrides {
    #[serde(default)]
    pub language: Option<ProvLanguage>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub time_format: Option<TimeFormat>,
    #[serde(default)]
    pub ringtone: Option<Ringtone>,
}

impl PhoneOverrides {
    pub fn validate(&self) -> Result<(), TelephonyError> {
        match &self.timezone {
            Some(zone) => validate_timezone(zone),
            None => Ok(()),
        }
    }
}

/// Impostazioni che i generatori scrivono nel file (e che il dettaglio del
/// telefono mostra).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EffectiveSettings {
    pub language: ProvLanguage,
    pub timezone: String,
    /// `None`: il file non scrive il formato dell'ora.
    pub time_format: Option<TimeFormat>,
    pub ringtone: Ringtone,
}

/// Override del telefono, altrimenti impostazione del tenant, altrimenti
/// predefinito. Fuso: override → `prov.timezone` → `tenant_tz`
/// (`TenantSettings.timezone`).
pub fn effective_settings(
    tenant_tz: &str,
    prov: &ProvisioningSettings,
    overrides: &PhoneOverrides,
) -> EffectiveSettings {
    EffectiveSettings {
        language: overrides.language.unwrap_or(prov.language),
        timezone: overrides
            .timezone
            .clone()
            .or_else(|| prov.timezone.clone())
            .unwrap_or_else(|| tenant_tz.to_string()),
        time_format: overrides.time_format.or(prov.time_format),
        ringtone: overrides.ringtone.unwrap_or(prov.ringtone),
    }
}

/// Fuso IANA conosciuto da `jiff` (al massimo 64 caratteri `[A-Za-z0-9/_+-]`).
pub fn validate_timezone(zone: &str) -> Result<(), TelephonyError> {
    let shaped = (1..=64).contains(&zone.len())
        && !zone.contains("..")
        && zone
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'+' | b'-'));
    if shaped && jiff::tz::TimeZone::get(zone).is_ok() {
        Ok(())
    } else {
        Err(TelephonyError::InvalidValue(format!(
            "fuso orario non valido: {}",
            super::clean_user_agent(zone)
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prov() -> ProvisioningSettings {
        ProvisioningSettings {
            token: "t".repeat(32),
            previous_token: None,
            previous_until: None,
            sip_host: None,
            resync_min: 60,
            language: ProvLanguage::It,
            networks: vec![],
            timezone: None,
            time_format: None,
            ringtone: Ringtone::Default,
        }
    }

    #[test]
    fn override_beats_tenant_beats_default() {
        let none = PhoneOverrides::default();
        let e = effective_settings("Europe/Rome", &prov(), &none);
        assert_eq!(
            e,
            EffectiveSettings {
                language: ProvLanguage::It,
                timezone: "Europe/Rome".into(),
                time_format: None,
                ringtone: Ringtone::Default,
            }
        );
        let mut tenant = prov();
        tenant.language = ProvLanguage::En;
        tenant.time_format = Some(TimeFormat::H24);
        tenant.ringtone = Ringtone::Ring3;
        tenant.timezone = Some("Europe/London".into());
        let e = effective_settings("Europe/Rome", &tenant, &none);
        assert_eq!(e.language, ProvLanguage::En);
        assert_eq!(e.timezone, "Europe/London");
        assert_eq!(e.time_format, Some(TimeFormat::H24));
        assert_eq!(e.ringtone, Ringtone::Ring3);
        let phone = PhoneOverrides {
            language: Some(ProvLanguage::It),
            timezone: Some("UTC".into()),
            time_format: Some(TimeFormat::H12),
            ringtone: Some(Ringtone::Ring1),
        };
        let e = effective_settings("Europe/Rome", &tenant, &phone);
        assert_eq!(e.language, ProvLanguage::It);
        assert_eq!(e.timezone, "UTC");
        assert_eq!(e.time_format, Some(TimeFormat::H12));
        assert_eq!(e.ringtone, Ringtone::Ring1);
        // Serde: valori in minuscolo, campi assenti ereditati.
        assert_eq!(serde_json::to_value(TimeFormat::H12).unwrap(), "h12");
        assert_eq!(serde_json::to_value(Ringtone::Ring5).unwrap(), "ring5");
        let o: PhoneOverrides = serde_json::from_str(r#"{"ringtone":"ring2"}"#).unwrap();
        assert_eq!(o.ringtone, Some(Ringtone::Ring2));
        assert_eq!(o.language, None);
    }

    #[test]
    fn phone_timezone_falls_back_to_tenant_timezone() {
        let none = PhoneOverrides::default();
        assert_eq!(
            effective_settings("Europe/Rome", &prov(), &none).timezone,
            "Europe/Rome"
        );
        let mut tenant = prov();
        tenant.timezone = Some("Europe/Paris".into());
        assert_eq!(
            effective_settings("Europe/Rome", &tenant, &none).timezone,
            "Europe/Paris"
        );
        let phone = PhoneOverrides {
            timezone: Some("Europe/Berlin".into()),
            ..PhoneOverrides::default()
        };
        assert_eq!(
            effective_settings("Europe/Rome", &tenant, &phone).timezone,
            "Europe/Berlin"
        );
    }

    #[test]
    fn invalid_timezone_is_rejected() {
        for ok in ["Europe/Rome", "UTC", "America/New_York", "Asia/Kolkata"] {
            assert!(validate_timezone(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "Europe/Atlantide",
            "../etc/passwd",
            "Europe/Rome\n",
            &"A".repeat(65),
        ] {
            assert!(validate_timezone(bad).is_err(), "{bad:?}");
        }
        let o = PhoneOverrides {
            timezone: Some("Marte/Olympus".into()),
            ..PhoneOverrides::default()
        };
        assert!(o.validate().is_err());
        assert!(PhoneOverrides::default().validate().is_ok());
    }
}
