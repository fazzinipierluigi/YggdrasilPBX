pub mod date;
pub mod query;

/// Durata come orologio: `m:ss` sotto l'ora, `h:mm:ss` da un'ora in su. Un
/// valore negativo (orologi non allineati) vale zero.
pub fn clock(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let (hours, minutes, seconds) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn clock_shows_hours_only_from_one_hour() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(65), "1:05");
        assert_eq!(clock(3599), "59:59");
        assert_eq!(clock(3600), "1:00:00");
        assert_eq!(clock(4500), "1:15:00");
        assert_eq!(clock(36_005), "10:00:05");
        assert_eq!(clock(-3), "0:00");
    }
}
