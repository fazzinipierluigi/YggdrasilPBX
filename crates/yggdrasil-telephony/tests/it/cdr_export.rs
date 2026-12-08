//! Esportazione CSV del registro: funzioni pure (campi, intestazione, date,
//! percorso riassunto). Niente database.

use mongodb::bson::DateTime;
use yggdrasil_telephony::cdr::export::{Masking, csv_field, csv_header, csv_row, path_summary};
use yggdrasil_telephony::cdr::record::{CdrRecord, Direction, OutcomeKind, Party, PartyKind, Step};

fn labels() -> Masking {
    fn direction(value: &str) -> String {
        match value {
            "inbound" => "Entrata".to_string(),
            other => other.to_string(),
        }
    }
    fn outcome(value: &str) -> String {
        match value {
            "answered" => "Risposta".to_string(),
            other => other.to_string(),
        }
    }
    Masking {
        direction_label: direction,
        outcome_label: outcome,
    }
}

fn step(kind: &str, subject: &str, name: Option<&str>) -> Step {
    Step {
        offset_ms: 0,
        kind: kind.to_string(),
        subject: subject.to_string(),
        subject_kind: PartyKind::TenantNumber,
        outcome: None,
        duration_ms: None,
        detail: None,
        from: None,
        name: name.map(str::to_string),
    }
}

fn record() -> CdrRecord {
    CdrRecord {
        id: "1.1".to_string(),
        // 2026-06-15 22:30:00 UTC
        started_at: DateTime::from_millis(1_781_562_600_000),
        answered_at: Some(DateTime::from_millis(1_781_562_608_000)),
        ended_at: DateTime::from_millis(1_781_562_700_000),
        total_ms: 100_000,
        talk_ms: 92_000,
        direction: Direction::Inbound,
        caller: Party {
            kind: PartyKind::External,
            number: "+39 333 ••• •567".to_string(),
            name: Some("Rossi".to_string()),
            e164: None,
            country: None,
            contact: None,
        },
        callee: Party {
            kind: PartyKind::Extension,
            number: "201".to_string(),
            name: Some("Anna".to_string()),
            e164: None,
            country: None,
            contact: None,
        },
        outcome: OutcomeKind::Answered,
        answered_by: Some("201".to_string()),
        incomplete: false,
        steps: vec![
            step("inbound_trunk", "trunk-a", None),
            step("ivr", "Principale", None),
            step("queue_enter", "600", Some("Vendite")),
        ],
        search_numbers: vec![],
        search_extensions: vec!["201".to_string()],
    }
}

fn utc() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::UTC
}

#[test]
fn formula_prefixes_get_an_apostrophe() {
    for value in [
        "=HYPERLINK(\"http://x\")",
        "+39 333 ••• •567",
        "-1+2",
        "@SUM(A1)",
        "\tcella",
        "\rcella",
    ] {
        assert!(csv_field(value).starts_with(['\'', '"']), "{value}");
        assert!(csv_field(value).contains('\''), "{value}");
    }
    assert_eq!(csv_field("+39 333"), "'+39 333");
    assert_eq!(csv_field("Rossi"), "Rossi");
    assert_eq!(csv_field("201"), "201");
    assert_eq!(csv_field(""), "");
}

#[test]
fn semicolons_and_quotes_are_escaped() {
    assert_eq!(csv_field("a;b"), "\"a;b\"");
    assert_eq!(csv_field("di \"Rossi\""), "\"di \"\"Rossi\"\"\"");
    assert_eq!(csv_field("riga\ndue"), "\"riga\ndue\"");
    // La neutralizzazione precede le virgolette.
    assert_eq!(csv_field("=a;b"), "\"'=a;b\"");
}

#[test]
fn header_starts_with_bom() {
    let header = csv_header();
    assert!(header.starts_with('\u{feff}'));
    assert!(header.ends_with("\r\n"));
    let columns: Vec<&str> = header
        .trim_start_matches('\u{feff}')
        .trim_end()
        .split(';')
        .collect();
    assert_eq!(columns.len(), 13);
    assert_eq!(columns[0], "Data e ora");
    assert_eq!(columns[12], "Registrata");
}

#[test]
fn dates_use_the_tenant_timezone() {
    let rome = jiff::tz::TimeZone::get("Europe/Rome").unwrap();
    let row = csv_row(&record(), &labels(), &rome);
    assert!(row.starts_with("2026-06-16 00:30:00;"), "{row}");
    let row = csv_row(&record(), &labels(), &utc());
    assert!(row.starts_with("2026-06-15 22:30:00;"), "{row}");
}

#[test]
fn path_summary_joins_steps() {
    assert_eq!(
        path_summary(&record()),
        "IVR Principale → coda Vendite → interno 201"
    );
    let mut bare = record();
    bare.steps.clear();
    bare.answered_by = None;
    assert_eq!(path_summary(&bare), "");
}

#[test]
fn row_has_all_columns_and_the_recorded_flag() {
    let mut call = record();
    let row = csv_row(&call, &labels(), &utc());
    let fields: Vec<&str> = row.trim_end().split(';').collect();
    assert_eq!(fields.len(), 13, "{row}");
    assert_eq!(fields[1], "'+39 333 ••• •567");
    assert_eq!(fields[2], "Rossi");
    assert_eq!(fields[3], "201");
    assert_eq!(fields[5], "Entrata");
    assert_eq!(fields[6], "Risposta");
    assert_eq!(fields[7], "92");
    assert_eq!(fields[8], "8");
    assert_eq!(fields[9], "trunk-a");
    assert_eq!(fields[10], "201");
    assert_eq!(fields[12], "no");
    call.steps.push(step("recording", "201", Some("rule")));
    let row = csv_row(&call, &labels(), &utc());
    assert!(row.trim_end().ends_with(";sì"), "{row}");
    assert!(row.ends_with("\r\n"));
}

#[test]
fn hostile_external_name_is_neutralized() {
    let mut call = record();
    call.caller.name = Some("=HYPERLINK(\"http://x\")".to_string());
    let row = csv_row(&call, &labels(), &utc());
    assert!(row.contains(";\"'=HYPERLINK(\"\"http://x\"\")\";"), "{row}");
}
