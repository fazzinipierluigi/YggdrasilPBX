//! Attese, scarto, `Retry-After`, esito di un tentativo e sospensione (spec
//! §10.3-§10.6), puro: lo scarto casuale arriva già estratto.

use std::time::Duration;

use super::WebhookTimings;

/// Perché un tentativo non è riuscito; il codice (`code`) è quello del campo
/// `error` dei tentativi, mai il testo di una libreria.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptError {
    Timeout,
    Connect,
    Dns,
    Tls,
    Redirect,
    HttpStatus,
    BlockedAddress,
    InsecureUrl,
    Internal,
}

impl AttemptError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Connect => "connect",
            Self::Dns => "dns",
            Self::Tls => "tls",
            Self::Redirect => "redirect",
            Self::HttpStatus => "http_status",
            Self::BlockedAddress => "blocked_address",
            Self::InsecureUrl => "insecure_url",
            Self::Internal => "internal",
        }
    }

    /// Configurazione, non guasto passeggero: nessun altro tentativo.
    pub fn is_final(self) -> bool {
        matches!(self, Self::BlockedAddress | Self::InsecureUrl)
    }
}

/// Esito di un tentativo di consegna.
#[derive(Debug, Clone, PartialEq)]
pub struct AttemptOutcome {
    pub duration: Duration,
    pub status_code: Option<u16>,
    pub error: Option<AttemptError>,
    pub retry_after: Option<Duration>,
}

/// `Retry-After` in secondi interi non negativi, solo su 429 e 503; date
/// HTTP, numeri negativi o decimali e testo qualunque si ignorano.
pub fn parse_retry_after(status: u16, value: Option<&str>) -> Option<Duration> {
    if !matches!(status, 429 | 503) {
        return None;
    }
    let text = value?.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok().map(Duration::from_secs)
}

/// Attesa dopo il tentativo `attempt` (da 1): la voce della tabella con lo
/// scarto (`jitter` in [-1, 1] scala ±`timings.jitter`), oppure `Retry-After`
/// (con tetto) se maggiore. `None` dopo l'ultimo tentativo.
pub fn delay_after(
    attempt: u32,
    retry_after: Option<Duration>,
    timings: &WebhookTimings,
    jitter: f64,
) -> Option<Duration> {
    let index = usize::try_from(attempt.checked_sub(1)?).ok()?;
    let base = *timings.schedule.get(index)?;
    let jitter = if jitter.is_finite() {
        jitter.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let factor = (1.0 + jitter * timings.jitter).max(0.0);
    let table = base.mul_f64(factor);
    let requested = retry_after.map_or(Duration::ZERO, |wait| wait.min(timings.retry_after_cap));
    Some(table.max(requested))
}

/// Che cosa fare dopo un tentativo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Delivered,
    Retry(Duration),
    Failed,
}

/// Esito → decisione: consegnata (2xx senza errori), da ritentare dopo
/// l'attesa, o fallita (errore definitivo o tentativi finiti).
pub fn verdict(
    outcome: &AttemptOutcome,
    attempt: u32,
    timings: &WebhookTimings,
    jitter: f64,
) -> Verdict {
    match outcome.error {
        None if outcome
            .status_code
            .is_some_and(|code| (200..300).contains(&code)) =>
        {
            Verdict::Delivered
        }
        Some(error) if error.is_final() => Verdict::Failed,
        _ => match delay_after(attempt, outcome.retry_after, timings, jitter) {
            Some(wait) => Verdict::Retry(wait),
            None => Verdict::Failed,
        },
    }
}

/// Il webhook si sospende alla consegna fallita numero `suspend_after` di fila.
pub fn should_suspend(consecutive_failures: u32, timings: &WebhookTimings) -> bool {
    consecutive_failures >= timings.suspend_after
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    fn outcome(status: Option<u16>, error: Option<AttemptError>) -> AttemptOutcome {
        AttemptOutcome {
            duration: Duration::from_millis(5),
            status_code: status,
            error,
            retry_after: None,
        }
    }

    #[test]
    fn schedule_without_jitter() {
        let timings = WebhookTimings::default();
        let expected = [10, 60, 300, 1800, 7200, 21_600, 43_200];
        for (index, wait) in expected.iter().enumerate() {
            let attempt = u32::try_from(index).unwrap() + 1;
            assert_eq!(
                delay_after(attempt, None, &timings, 0.0),
                Some(secs(*wait)),
                "dopo il tentativo {attempt}"
            );
        }
        assert_eq!(delay_after(8, None, &timings, 0.0), None);
        assert_eq!(delay_after(9, None, &timings, 0.0), None);
        assert_eq!(delay_after(0, None, &timings, 0.0), None);
    }

    #[test]
    fn jitter_stays_within_ten_percent() {
        let timings = WebhookTimings::default();
        let low = delay_after(1, None, &timings, -1.0).unwrap();
        let high = delay_after(1, None, &timings, 1.0).unwrap();
        assert!(low.abs_diff(secs(9)) < Duration::from_millis(1), "{low:?}");
        assert!(
            high.abs_diff(secs(11)) < Duration::from_millis(1),
            "{high:?}"
        );
        // Fuori da [-1, 1] o non finito: ricondotto nei limiti.
        assert_eq!(delay_after(1, None, &timings, 50.0), Some(high));
        assert_eq!(delay_after(1, None, &timings, f64::NAN), Some(secs(10)));
    }

    #[test]
    fn retry_after_ignores_dates_and_caps() {
        let timings = WebhookTimings::default();
        assert_eq!(parse_retry_after(429, Some("120")), Some(secs(120)));
        assert_eq!(parse_retry_after(503, Some("0")), Some(secs(0)));
        for value in ["Wed, 21 Oct 2015 07:28:00 GMT", "-5", "abc", "", "1.5"] {
            assert_eq!(parse_retry_after(503, Some(value)), None, "{value}");
        }
        assert_eq!(parse_retry_after(429, None), None);
        assert_eq!(parse_retry_after(500, Some("120")), None);
        assert_eq!(parse_retry_after(200, Some("120")), None);
        // Maggiore della tabella: vince; minore: vince la tabella.
        assert_eq!(
            delay_after(1, Some(secs(120)), &timings, 0.0),
            Some(secs(120))
        );
        assert_eq!(delay_after(2, Some(secs(5)), &timings, 0.0), Some(secs(60)));
        // Tetto di un'ora.
        let huge = parse_retry_after(429, Some("1000000000"));
        assert_eq!(delay_after(1, huge, &timings, 0.0), Some(secs(3600)));
        // Il tetto non accorcia la tabella.
        assert_eq!(delay_after(7, huge, &timings, 0.0), Some(secs(43_200)));
    }

    #[test]
    fn verdicts() {
        let timings = WebhookTimings::default();
        assert_eq!(
            verdict(&outcome(Some(204), None), 1, &timings, 0.0),
            Verdict::Delivered
        );
        for error in [AttemptError::BlockedAddress, AttemptError::InsecureUrl] {
            assert!(error.is_final());
            assert_eq!(
                verdict(&outcome(None, Some(error)), 1, &timings, 0.0),
                Verdict::Failed
            );
        }
        for error in [
            AttemptError::Timeout,
            AttemptError::Connect,
            AttemptError::Dns,
            AttemptError::Tls,
            AttemptError::Redirect,
            AttemptError::HttpStatus,
            AttemptError::Internal,
        ] {
            assert!(!error.is_final());
        }
        let mut late = outcome(Some(503), Some(AttemptError::HttpStatus));
        late.retry_after = Some(secs(30));
        assert_eq!(
            verdict(&late, 7, &timings, 0.0),
            Verdict::Retry(secs(43_200))
        );
        assert_eq!(verdict(&late, 8, &timings, 0.0), Verdict::Failed);
        let mut soon = outcome(Some(429), Some(AttemptError::HttpStatus));
        soon.retry_after = Some(secs(120));
        assert_eq!(verdict(&soon, 1, &timings, 0.0), Verdict::Retry(secs(120)));
        assert_eq!(
            verdict(
                &outcome(Some(302), Some(AttemptError::Redirect)),
                1,
                &timings,
                0.0
            ),
            Verdict::Retry(secs(10))
        );
        // Un errore di rete dopo uno stato 2xx (corpo che non finisce) non è una consegna.
        assert_eq!(
            verdict(
                &outcome(Some(200), Some(AttemptError::Timeout)),
                2,
                &timings,
                0.0
            ),
            Verdict::Retry(secs(60))
        );
    }

    #[test]
    fn error_codes_are_the_wire_codes() {
        let codes = [
            (AttemptError::Timeout, "timeout"),
            (AttemptError::Connect, "connect"),
            (AttemptError::Dns, "dns"),
            (AttemptError::Tls, "tls"),
            (AttemptError::Redirect, "redirect"),
            (AttemptError::HttpStatus, "http_status"),
            (AttemptError::BlockedAddress, "blocked_address"),
            (AttemptError::InsecureUrl, "insecure_url"),
            (AttemptError::Internal, "internal"),
        ];
        for (error, code) in codes {
            assert_eq!(error.code(), code);
        }
    }

    #[test]
    fn suspend_at_ten() {
        let timings = WebhookTimings::default();
        assert!(!should_suspend(9, &timings));
        assert!(should_suspend(10, &timings));
        assert!(should_suspend(11, &timings));
    }
}
