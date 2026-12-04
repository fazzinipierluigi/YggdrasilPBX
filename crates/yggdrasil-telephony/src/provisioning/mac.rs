//! Indirizzo MAC di un telefono, normalizzato in 12 cifre esadecimali minuscole.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::TelephonyError;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Mac(String);

impl Mac {
    /// Accetta 12 cifre esadecimali, con separatori `:`, `-` o `.` e
    /// maiuscole; norma in minuscolo senza separatori.
    pub fn parse(text: &str) -> Result<Mac, TelephonyError> {
        let digits: String = text
            .chars()
            .filter(|c| !matches!(c, ':' | '-' | '.'))
            .collect();
        if digits.len() != 12 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(TelephonyError::InvalidValue(format!(
                "MAC non valido: {}",
                crate::provisioning::clean_user_agent(text)
            )));
        }
        Ok(Mac(digits.to_ascii_lowercase()))
    }

    /// 12 cifre minuscole.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `80:5e:c0:aa:16:01`.
    pub fn display(&self) -> String {
        self.0
            .as_bytes()
            .chunks(2)
            .map(|c| std::str::from_utf8(c).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(":")
    }
}

impl Serialize for Mac {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Mac {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Mac, D::Error> {
        let text = String::deserialize(d)?;
        Mac::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_accepts_separators_and_uppercase() {
        for text in ["80:5E:C0:AA:16:01", "80-5e-c0-aa-16-01", "805e.c0aa.1601"] {
            assert_eq!(Mac::parse(text).unwrap().as_str(), "805ec0aa1601", "{text}");
        }
    }

    #[test]
    fn mac_rejects_wrong_length_and_non_hex() {
        for text in [
            "",
            "805ec0aa160",
            "805ec0aa16011",
            "805ec0aa160g",
            "80:5e:c0:aa:16",
        ] {
            assert!(Mac::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn mac_display_uses_colons() {
        assert_eq!(
            Mac::parse("805EC0AA1601").unwrap().display(),
            "80:5e:c0:aa:16:01"
        );
    }
}
