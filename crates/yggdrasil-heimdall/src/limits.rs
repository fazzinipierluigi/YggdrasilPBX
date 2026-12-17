//! Limiti del motore dei passi e degli attuatori (spec §11). Le costanti
//! sono quelle documentate: chi le cambia cambia anche la spec e il test
//! `limits_are_the_documented_ones`.

use std::ops::RangeInclusive;

/// Passi di un attuatore, rami compresi.
pub const MAX_STEPS: usize = 100;
/// Annidamento dei rami (`if`, `on_error`).
pub const MAX_DEPTH: usize = 5;
/// Condizioni di un `if`.
pub const MAX_CONDITIONS: usize = 10;
/// Intestazioni di una richiesta.
pub const MAX_HEADERS: usize = 20;
/// Lunghezza dell'URL (modello), in caratteri.
pub const MAX_URL_CHARS: usize = 2048;
/// Corpo della richiesta (modello), in byte.
pub const MAX_BODY_BYTES: usize = 16 * 1024;
/// Corpo della risposta letto al massimo, in byte.
pub const MAX_RESPONSE_BYTES: usize = 256 * 1024;
/// `timeout_s` di un passo `http`.
pub const STEP_TIMEOUT_S: RangeInclusive<u8> = 1..=30;
/// `timeout_s` se il passo non lo dice.
pub const DEFAULT_STEP_TIMEOUT_S: u8 = 5;
/// `limits.total_s` di un attuatore.
pub const TOTAL_S: RangeInclusive<u32> = 10..=900;
/// `limits.total_s` se non lo si dice.
pub const DEFAULT_TOTAL_S: u32 = 120;
/// Secondi che la rete di sicurezza del canale (`TIMEOUT(absolute)`) aggiunge
/// a `limits.total_s`.
pub const SAFETY_MARGIN_S: u32 = 15;
/// Esecuzioni insieme di attuatori per tenant.
pub const MAX_RUNS_PER_TENANT: usize = 20;
/// Esecuzioni insieme sulla piattaforma.
pub const MAX_RUNS_PLATFORM: usize = 200;
/// Attuatori per tenant.
pub const MAX_ACTUATORS_PER_TENANT: usize = 200;
/// Instradamenti dinamici per tenant (spec del pezzo 3, §12).
pub const MAX_DYNAMIC_ROUTES_PER_TENANT: usize = 200;
/// Instradamenti dinamici al più su un percorso di passi automatici (spec
/// del pezzo 3, §11).
pub const MAX_DYNAMIC_CHAIN: usize = 3;
/// Esecuzioni insieme di instradamenti dinamici per tenant; quelle degli
/// attuatori restano [`MAX_RUNS_PER_TENANT`], la piattaforma
/// [`MAX_RUNS_PLATFORM`] in comune (spec del pezzo 3, §12).
pub const MAX_ROUTE_RUNS_PER_TENANT: usize = 50;
/// Variabili di un'esecuzione.
pub const MAX_VARS: usize = 64;
/// Valore di una variabile, in byte.
pub const MAX_VAR_BYTES: usize = 4096;
/// Lunghezza di una regex, in caratteri.
pub const MAX_REGEX_CHARS: usize = 256;
/// `size_limit` del compilatore delle regex, in byte.
pub const REGEX_SIZE_LIMIT: usize = 64 * 1024;
/// Voci di passo nel registro di un'esecuzione.
pub const MAX_RUN_STEPS: usize = 200;
/// Corpi di richiesta e risposta nel registro, in byte.
pub const MAX_LOGGED_BODY: usize = 4096;
/// Valori delle variabili nel registro, in caratteri.
pub const MAX_LOGGED_VAR: usize = 256;
/// `wait.seconds`.
pub const WAIT_S: RangeInclusive<u8> = 1..=60;
/// `read_digits.max_digits`.
pub const MAX_DIGITS: RangeInclusive<u8> = 1..=32;
/// `read_digits.timeout_s`.
pub const READ_DIGITS_TIMEOUT_S: RangeInclusive<u8> = 1..=60;

#[cfg(test)]
mod tests {
    use super::*;

    /// Limiti dell'instradamento dinamico (spec del pezzo 3, §12).
    #[test]
    fn dynamic_route_limits_are_the_documented_ones() {
        assert_eq!(MAX_DYNAMIC_ROUTES_PER_TENANT, 200);
        assert_eq!(MAX_DYNAMIC_CHAIN, 3);
        assert_eq!(MAX_ROUTE_RUNS_PER_TENANT, 50);
        assert_eq!(MAX_RUNS_PER_TENANT, 20);
        assert_eq!(MAX_RUNS_PLATFORM, 200);
    }

    #[test]
    fn limits_are_the_documented_ones() {
        assert_eq!(MAX_STEPS, 100);
        assert_eq!(MAX_DEPTH, 5);
        assert_eq!(MAX_CONDITIONS, 10);
        assert_eq!(MAX_HEADERS, 20);
        assert_eq!(MAX_URL_CHARS, 2048);
        assert_eq!(MAX_BODY_BYTES, 16_384);
        assert_eq!(MAX_RESPONSE_BYTES, 262_144);
        assert_eq!((*STEP_TIMEOUT_S.start(), *STEP_TIMEOUT_S.end()), (1, 30));
        assert_eq!(DEFAULT_STEP_TIMEOUT_S, 5);
        assert_eq!((*TOTAL_S.start(), *TOTAL_S.end()), (10, 900));
        assert_eq!(DEFAULT_TOTAL_S, 120);
        assert!(TOTAL_S.contains(&DEFAULT_TOTAL_S));
        assert!(STEP_TIMEOUT_S.contains(&DEFAULT_STEP_TIMEOUT_S));
        assert_eq!(SAFETY_MARGIN_S, 15);
        assert_eq!(MAX_RUNS_PER_TENANT, 20);
        assert_eq!(MAX_RUNS_PLATFORM, 200);
        assert_eq!(MAX_ACTUATORS_PER_TENANT, 200);
        assert_eq!(MAX_VARS, 64);
        assert_eq!(MAX_VAR_BYTES, 4096);
        assert_eq!(MAX_REGEX_CHARS, 256);
        assert_eq!(REGEX_SIZE_LIMIT, 65_536);
        assert_eq!(MAX_RUN_STEPS, 200);
        assert_eq!(MAX_LOGGED_BODY, 4096);
        assert_eq!(MAX_LOGGED_VAR, 256);
        assert_eq!((*WAIT_S.start(), *WAIT_S.end()), (1, 60));
        assert_eq!((*MAX_DIGITS.start(), *MAX_DIGITS.end()), (1, 32));
        assert_eq!(
            (*READ_DIGITS_TIMEOUT_S.start(), *READ_DIGITS_TIMEOUT_S.end()),
            (1, 60)
        );
    }
}
