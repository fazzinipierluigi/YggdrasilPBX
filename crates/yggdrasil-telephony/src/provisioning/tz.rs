//! Scarti da UTC dei fusi IANA, condivisi dai file dei produttori.

use jiff::tz::TimeZone;

/// Scarto da UTC (secondi) a metà gennaio e a metà luglio di quest'anno;
/// fuso sconosciuto: `None`.
pub fn offsets_jan_jul(zone: &str) -> Option<(i32, i32)> {
    let tz = TimeZone::get(zone).ok()?;
    let year = jiff::Zoned::now().year();
    let at = |month: i8| -> Option<i32> {
        let utc = jiff::civil::date(year, month, 15)
            .at(12, 0, 0, 0)
            .to_zoned(TimeZone::UTC)
            .ok()?;
        Some(tz.to_offset(utc.timestamp()).seconds())
    };
    Some((at(1)?, at(7)?))
}

/// Scarto da UTC (secondi) in questo momento; fuso sconosciuto: `None`.
pub fn offset_now_secs(zone: &str) -> Option<i32> {
    TimeZone::get(zone)
        .ok()
        .map(|tz| tz.to_offset(jiff::Timestamp::now()).seconds())
}
