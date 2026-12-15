//! Istante in millisecondi Unix, nel JSON in RFC 3339.

use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const NANOS_PER_MILLI: i128 = 1_000_000;

/// Istante in millisecondi Unix (come `bson::DateTime`). Nel JSON è il
/// testo RFC 3339 di `bson::DateTime::try_to_rfc3339_string`, frazioni di
/// secondo comprese: `2023-11-14T22:13:20Z`, `2023-11-14T22:13:20.123Z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub i64);

impl Timestamp {
    /// Testo RFC 3339 in UTC; `None` fuori dagli anni 0-9999, dove anche
    /// `bson::DateTime::try_to_rfc3339_string` fallisce.
    pub fn to_rfc3339(self) -> Option<String> {
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(self.0) * NANOS_PER_MILLI)
            .ok()?
            .format(&Rfc3339)
            .ok()
    }

    /// Legge un testo RFC 3339, troncato al millisecondo come
    /// `bson::DateTime::parse_rfc3339_str`.
    pub fn parse_rfc3339(text: &str) -> Option<Timestamp> {
        let at = OffsetDateTime::parse(text, &Rfc3339).ok()?;
        i64::try_from(at.unix_timestamp_nanos() / NANOS_PER_MILLI)
            .ok()
            .map(Timestamp)
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.to_rfc3339() {
            Some(text) => s.serialize_str(&text),
            None => Err(S::Error::custom(format!(
                "data fuori dagli anni 0-9999: {} ms",
                self.0
            ))),
        }
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Timestamp, D::Error> {
        let text = String::deserialize(d)?;
        Timestamp::parse_rfc3339(&text)
            .ok_or_else(|| D::Error::custom(format!("data RFC 3339 non valida: {text}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Outcome = Result<(), serde_json::Error>;

    fn json(ms: i64) -> String {
        serde_json::to_string(&Timestamp(ms)).unwrap_or_default()
    }

    #[test]
    fn timestamp_writes_rfc3339_with_and_without_millis() {
        assert_eq!(json(0), "\"1970-01-01T00:00:00Z\"");
        assert_eq!(json(1_700_000_000_000), "\"2023-11-14T22:13:20Z\"");
        assert_eq!(json(1_700_000_000_123), "\"2023-11-14T22:13:20.123Z\"");
        assert_eq!(json(-1_000), "\"1969-12-31T23:59:59Z\"");
        assert_eq!(json(253_402_300_799_999), "\"9999-12-31T23:59:59.999Z\"");
    }

    #[test]
    fn timestamp_none_is_null() -> Outcome {
        assert_eq!(serde_json::to_string(&None::<Timestamp>)?, "null");
        Ok(())
    }

    #[test]
    fn timestamp_round_trips() -> Outcome {
        for ms in [
            0,
            1_700_000_000_000,
            1_700_000_000_123,
            -1_000,
            253_402_300_799_999,
        ] {
            let text = json(ms);
            assert_eq!(serde_json::from_str::<Timestamp>(&text)?, Timestamp(ms));
        }
        Ok(())
    }

    #[test]
    fn timestamp_reads_offsets_and_rejects_garbage() -> Outcome {
        assert_eq!(
            serde_json::from_str::<Timestamp>("\"2023-11-14T23:13:20.123+01:00\"")?,
            Timestamp(1_700_000_000_123)
        );
        assert!(serde_json::from_str::<Timestamp>("\"ieri\"").is_err());
        assert!(serde_json::from_str::<Timestamp>("1700000000000").is_err());
        Ok(())
    }

    /// Fuori dagli anni 0-9999 bson non sa scrivere la data: nemmeno qui.
    #[test]
    fn timestamp_out_of_range_is_an_error() {
        assert!(serde_json::to_string(&Timestamp(253_402_300_800_000)).is_err());
        assert!(serde_json::to_string(&Timestamp(i64::MIN)).is_err());
    }
}
