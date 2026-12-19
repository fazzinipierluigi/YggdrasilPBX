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
/// Testo dei passi `script` (righe di `log`, URL, messaggi d'errore) nel
/// registro di un'esecuzione, in byte: 200 passi pieni passerebbero i
/// 16 MiB di un documento BSON.
pub const MAX_LOGGED_SCRIPT_TEXT: usize = 1024 * 1024;
/// `wait.seconds`.
pub const WAIT_S: RangeInclusive<u8> = 1..=60;
/// `read_digits.max_digits`.
pub const MAX_DIGITS: RangeInclusive<u8> = 1..=32;
/// `read_digits.timeout_s`.
pub const READ_DIGITS_TIMEOUT_S: RangeInclusive<u8> = 1..=60;

// Script (spec `2026-12-17-phase5-muspell-js-design.md`, §18, e Valori del
// piano): chi le cambia cambia anche la spec e
// `script_limits_are_the_documented_ones`.

/// Script per tenant.
pub const MAX_SCRIPTS_PER_TENANT: usize = 200;
/// Codice di uno script, in byte.
pub const MAX_SCRIPT_CODE_BYTES: usize = 64 * 1024;
/// Permessi di rete di uno script.
pub const MAX_SCRIPT_NETWORK_GRANTS: usize = 10;
/// Permessi di credenziale di uno script.
pub const MAX_SCRIPT_CREDENTIAL_GRANTS: usize = 10;
/// Richieste `exec` di uno script (pezzo 4b).
pub const MAX_SCRIPT_EXEC_GRANTS: usize = 4;
/// Host di un permesso di credenziale.
pub const MAX_CREDENTIAL_HOSTS: usize = 10;
/// Regole degli argomenti di una richiesta `exec`.
pub const MAX_EXEC_ARG_RULES: usize = 16;
/// `read_paths` di una richiesta `exec`.
pub const MAX_EXEC_READ_PATHS: usize = 8;
/// `timeout_s` di un passo `script` (avvio, rete ed `exec` compresi).
pub const SCRIPT_TIMEOUT_S: RangeInclusive<u32> = 1..=30;
/// `timeout_s` di un passo `script` se non lo dice.
pub const DEFAULT_SCRIPT_TIMEOUT_S: u32 = 5;
/// Tempo della verifica della sintassi (`muspell check`), in secondi.
pub const SCRIPT_CHECK_TIMEOUT_S: u32 = 2;
/// Memoria di QuickJS, in MiB.
pub const SCRIPT_HEAP_MB: u32 = 64;
/// Pila di QuickJS, in KiB.
pub const SCRIPT_STACK_KB: u32 = 512;
/// Soglia del garbage collector di QuickJS, in MiB.
pub const SCRIPT_GC_THRESHOLD_MB: u32 = 8;
/// QuickJS si interrompe a `deadline_ms` meno questo margine.
pub const SCRIPT_INTERRUPT_MARGIN_MS: u64 = 100;
/// `RLIMIT_AS` del modo `run`, in MiB.
pub const SCRIPT_RUN_ADDRESS_SPACE_MB: u64 = 256;
/// `RLIMIT_AS` del lanciatore `exec` (pezzo 4b), in MiB.
pub const SCRIPT_EXEC_ADDRESS_SPACE_MB: u64 = 1024;
/// Richieste HTTP per corsa.
pub const MAX_SCRIPT_HTTP_REQUESTS: usize = 10;
/// Corpo di una richiesta HTTP dello script, in byte.
pub const MAX_SCRIPT_REQUEST_BODY: usize = 16 * 1024;
/// Corpo di una risposta HTTP allo script, in byte.
pub const MAX_SCRIPT_RESPONSE_BODY: usize = 256 * 1024;
/// `exec` per corsa (pezzo 4b).
pub const MAX_SCRIPT_EXEC_PER_RUN: usize = 3;
/// stdin di un programma, in byte (pezzo 4b).
pub const MAX_EXEC_STDIN: usize = 16 * 1024;
/// stdout di un programma, in byte (pezzo 4b).
pub const MAX_EXEC_STDOUT: usize = 64 * 1024;
/// stderr di un programma, in byte (pezzo 4b).
pub const MAX_EXEC_STDERR: usize = 16 * 1024;
/// Righe di `log` di una corsa.
pub const MAX_SCRIPT_LOG_LINES: usize = 50;
/// Caratteri di una riga di `log`.
pub const MAX_SCRIPT_LOG_CHARS: usize = 500;
/// `outputs` di un passo `script`.
pub const MAX_SCRIPT_OUTPUTS: usize = 16;
/// `destinations` di un passo `script`.
pub const MAX_SCRIPT_DESTINATIONS: usize = 10;
/// Valore restituito da `main`, in byte (JSON).
pub const MAX_SCRIPT_RESULT_BYTES: usize = 4096;
/// Processi `muspell` insieme sulla piattaforma.
pub const MAX_SCRIPT_PROCESSES_PLATFORM: usize = 32;
/// Processi `muspell` insieme per tenant.
pub const MAX_SCRIPT_PROCESSES_PER_TENANT: usize = 8;
/// Moduli standard che uno script Python può importare (spec Python, §13.1).
pub const PYTHON_MODULES: &[&str] = &[
    "json",
    "re",
    "datetime",
    "time",
    "math",
    "base64",
    "binascii",
    "hashlib",
    "string",
    "struct",
    "collections",
    "functools",
    "itertools",
    "operator",
];
/// Versione del linguaggio Python degli script.
pub const PYTHON_VERSION: &str = "3.14 (RustPython 0.6.0)";
/// Il processo esce al più questi millisecondi dopo il messaggio finale,
/// poi il server uccide il gruppo.
pub const SCRIPT_EXIT_GRACE_MS: u64 = 200;

// Database degli script (spec `2026-12-19-phase5-db-design.md`, §19, e
// Valori del piano): chi le cambia cambia anche la spec e
// `script_db_limits_are_the_documented_ones`.

/// Permessi di database di uno script.
pub const MAX_SCRIPT_DB_GRANTS: usize = 4;
/// Host di un permesso di database.
pub const MAX_DB_GRANT_HOSTS: usize = 10;
/// Operazioni `db` per corsa (`init.limits.max_db`).
pub const MAX_SCRIPT_DB_OPS: usize = 20;
/// Aperture di connessione per corsa: una per permesso, più le riaperture
/// dopo un tempo scaduto.
pub const MAX_SCRIPT_DB_CONNECTS: usize = 4;
/// Righe per operazione se lo script non lo dice.
pub const DEFAULT_DB_ROWS: usize = 100;
/// Righe per operazione, al più: oltre, `truncated`.
pub const MAX_DB_ROWS: usize = 1000;
/// Byte della risposta allo script per operazione (JSON mascherato): oltre,
/// `too_large`.
pub const MAX_DB_RESPONSE_BYTES: usize = 256 * 1024;
/// Byte di risposta allo script per corsa.
pub const MAX_DB_RUN_BYTES: usize = 1024 * 1024;
/// Byte ricevuti dal database per operazione (contatore dei flussi nostri).
pub const MAX_DB_WIRE_BYTES: usize = 4 * 1024 * 1024;
/// Testo SQL di un enunciato, in byte.
pub const MAX_DB_SQL_BYTES: usize = 16 * 1024;
/// Parametri di un enunciato.
pub const MAX_DB_PARAMS: usize = 100;
/// Parametri di un enunciato in tutto, in byte (anche il testo di uno solo).
pub const MAX_DB_PARAMS_BYTES: usize = 64 * 1024;
/// Enunciati di un `batch`.
pub const MAX_DB_BATCH: usize = 16;
/// Documenti di un `insert`.
pub const MAX_DB_INSERT_DOCS: usize = 100;
/// Filtro, modifica o documento di MongoDB, in byte.
pub const MAX_DB_DOC_BYTES: usize = 64 * 1024;
/// Tempo di un'operazione se lo script non lo dice, in millisecondi; al più
/// il tempo rimasto del passo meno [`SCRIPT_INTERRUPT_MARGIN_MS`].
pub const DEFAULT_DB_TIMEOUT_MS: u64 = 5000;
/// Tempo di connessione, in secondi, dentro il tempo dell'operazione.
pub const DB_CONNECT_TIMEOUT_S: u64 = 3;
/// Voci `db` nel registro di una corsa (una per operazione).
pub const MAX_LOGGED_DB_OPS: usize = 20;
/// Testo SQL (o filtro) mascherato nel registro, in byte.
pub const MAX_LOGGED_DB_SQL: usize = 1024;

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

    /// Limiti degli script (spec degli script, §18, e Valori del piano).
    #[test]
    fn script_limits_are_the_documented_ones() {
        assert_eq!(MAX_SCRIPTS_PER_TENANT, 200);
        assert_eq!(MAX_SCRIPT_CODE_BYTES, 65_536);
        assert_eq!(MAX_SCRIPT_NETWORK_GRANTS, 10);
        assert_eq!(MAX_SCRIPT_CREDENTIAL_GRANTS, 10);
        assert_eq!(MAX_SCRIPT_EXEC_GRANTS, 4);
        assert_eq!(MAX_CREDENTIAL_HOSTS, 10);
        assert_eq!(MAX_EXEC_ARG_RULES, 16);
        assert_eq!(MAX_EXEC_READ_PATHS, 8);
        assert_eq!(
            (*SCRIPT_TIMEOUT_S.start(), *SCRIPT_TIMEOUT_S.end()),
            (1, 30)
        );
        assert_eq!(DEFAULT_SCRIPT_TIMEOUT_S, 5);
        assert!(SCRIPT_TIMEOUT_S.contains(&DEFAULT_SCRIPT_TIMEOUT_S));
        assert_eq!(SCRIPT_CHECK_TIMEOUT_S, 2);
        assert_eq!(SCRIPT_HEAP_MB, 64);
        assert_eq!(SCRIPT_STACK_KB, 512);
        assert_eq!(SCRIPT_GC_THRESHOLD_MB, 8);
        assert_eq!(SCRIPT_INTERRUPT_MARGIN_MS, 100);
        assert_eq!(SCRIPT_RUN_ADDRESS_SPACE_MB, 256);
        assert_eq!(SCRIPT_EXEC_ADDRESS_SPACE_MB, 1024);
        assert_eq!(MAX_SCRIPT_HTTP_REQUESTS, 10);
        assert_eq!(MAX_SCRIPT_REQUEST_BODY, 16_384);
        assert_eq!(MAX_SCRIPT_RESPONSE_BODY, 262_144);
        assert_eq!(MAX_SCRIPT_EXEC_PER_RUN, 3);
        assert_eq!(MAX_EXEC_STDIN, 16_384);
        assert_eq!(MAX_EXEC_STDOUT, 65_536);
        assert_eq!(MAX_EXEC_STDERR, 16_384);
        assert_eq!(MAX_SCRIPT_LOG_LINES, 50);
        assert_eq!(MAX_SCRIPT_LOG_CHARS, 500);
        assert_eq!(MAX_SCRIPT_OUTPUTS, 16);
        assert_eq!(MAX_SCRIPT_DESTINATIONS, 10);
        assert_eq!(MAX_SCRIPT_RESULT_BYTES, 4096);
        assert_eq!(MAX_SCRIPT_PROCESSES_PLATFORM, 32);
        assert_eq!(MAX_SCRIPT_PROCESSES_PER_TENANT, 8);
        assert_eq!(SCRIPT_EXIT_GRACE_MS, 200);
        assert_eq!(
            PYTHON_MODULES,
            [
                "json",
                "re",
                "datetime",
                "time",
                "math",
                "base64",
                "binascii",
                "hashlib",
                "string",
                "struct",
                "collections",
                "functools",
                "itertools",
                "operator",
            ]
        );
        assert_eq!(PYTHON_MODULES.len(), 14);
        assert_eq!(PYTHON_VERSION, "3.14 (RustPython 0.6.0)");
    }

    /// Limiti dei database degli script (spec dei database, §19, e Valori
    /// del piano).
    #[test]
    fn script_db_limits_are_the_documented_ones() {
        assert_eq!(MAX_SCRIPT_DB_GRANTS, 4);
        assert_eq!(MAX_DB_GRANT_HOSTS, 10);
        assert_eq!(MAX_SCRIPT_DB_OPS, 20);
        assert_eq!(MAX_SCRIPT_DB_CONNECTS, 4);
        assert_eq!(DEFAULT_DB_ROWS, 100);
        assert_eq!(MAX_DB_ROWS, 1000);
        assert_eq!(MAX_DB_RESPONSE_BYTES, 262_144);
        assert_eq!(MAX_DB_RUN_BYTES, 1_048_576);
        assert_eq!(MAX_DB_WIRE_BYTES, 4_194_304);
        assert_eq!(MAX_DB_SQL_BYTES, 16_384);
        assert_eq!(MAX_DB_PARAMS, 100);
        assert_eq!(MAX_DB_PARAMS_BYTES, 65_536);
        assert_eq!(MAX_DB_BATCH, 16);
        assert_eq!(MAX_DB_INSERT_DOCS, 100);
        assert_eq!(MAX_DB_DOC_BYTES, 65_536);
        assert_eq!(DEFAULT_DB_TIMEOUT_MS, 5000);
        assert_eq!(DB_CONNECT_TIMEOUT_S, 3);
        assert_eq!(MAX_LOGGED_DB_OPS, 20);
        assert_eq!(MAX_LOGGED_DB_SQL, 1024);
        // Come HTTP (§19): stessa risposta per operazione.
        assert_eq!(MAX_DB_RESPONSE_BYTES, MAX_SCRIPT_RESPONSE_BODY);
        assert_eq!(MAX_LOGGED_DB_OPS, MAX_SCRIPT_DB_OPS);
    }

    /// Il predefinito di `timeout_s` letto da `yggdrasil-wire` è quello del
    /// motore.
    #[test]
    fn script_default_timeout_matches_wire() {
        assert_eq!(
            yggdrasil_wire::flow::DEFAULT_SCRIPT_TIMEOUT_S,
            DEFAULT_SCRIPT_TIMEOUT_S
        );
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
        assert_eq!(MAX_LOGGED_SCRIPT_TEXT, 1_048_576);
        assert_eq!((*WAIT_S.start(), *WAIT_S.end()), (1, 60));
        assert_eq!((*MAX_DIGITS.start(), *MAX_DIGITS.end()), (1, 32));
        assert_eq!(
            (*READ_DIGITS_TIMEOUT_S.start(), *READ_DIGITS_TIMEOUT_S.end()),
            (1, 60)
        );
    }
}
