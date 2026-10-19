//! Pagine di interni e code: funzioni pure dietro ricerca, ordinamento,
//! conteggi, avvisi dall'URL, membri delle code e strategie; credenziali SIP
//! (pannello mostrato una sola volta, `Debug` che oscura la password).

use leptos::prelude::*;
use std::cmp::Ordering;
use yggdrasil_ui::pages::extensions::{registered_label, visible_extensions};
use yggdrasil_ui::pages::manage::{
    CredentialsPanel, Sort, SortColumn, compare_numbers, count_label, encode_query, field_error,
    general_error, matches_search, notice_identifier, shown_label,
};
use yggdrasil_ui::pages::queues::{members_preview, visible_queues};
use yggdrasil_ui::server::{
    DUPLICATE_EXTENSION, ExtensionRow, INVALID_CALLER_ID, ManageError, QueueRow, RegistrationState,
    SERVICE_UNAVAILABLE, SipCredentials, Strategy, join_members, parse_members,
};

fn row(number: &str, name: &str, caller_id: Option<&str>) -> ExtensionRow {
    ExtensionRow {
        number: number.to_string(),
        display_name: name.to_string(),
        outbound_caller_id: caller_id.map(str::to_string),
        registration: RegistrationState::Unknown,
        active_calls: None,
    }
}

#[test]
fn search_matches_every_word_in_some_field_ignoring_case() {
    assert!(matches_search("", &["100", "Reception"]));
    assert!(matches_search("  ", &["100"]));
    assert!(matches_search("recep", &["100", "Reception"]));
    assert!(matches_search("RECEPTION 10", &["100", "Reception"]));
    assert!(!matches_search("reception 2", &["100", "Reception"]));
    assert!(matches_search("città", &["Città"]));
}

#[test]
fn numbers_sort_numerically_then_alphabetically() {
    let mut numbers = vec!["100", "9", "assistenza", "010", "10", "Banco", "20"];
    numbers.sort_by(|a, b| compare_numbers(a, b));
    assert_eq!(
        numbers,
        ["9", "10", "010", "20", "100", "assistenza", "Banco"]
    );
    assert_eq!(compare_numbers("100", "100"), Ordering::Equal);
}

#[test]
fn sort_comes_from_the_url_and_toggles() {
    let default = Sort::from_query(None);
    assert_eq!(
        default,
        Sort {
            column: SortColumn::Number,
            descending: false
        }
    );
    assert_eq!(Sort::from_query(Some("sconosciuto")), default);
    for value in ["numero", "numero-desc", "nome", "nome-desc"] {
        assert_eq!(Sort::from_query(Some(value)).query_value(), value);
    }
    let descending = default.toggled(SortColumn::Number);
    assert!(descending.descending);
    let by_name = descending.toggled(SortColumn::Name);
    assert_eq!(by_name.column, SortColumn::Name);
    assert!(!by_name.descending);
}

#[test]
fn extensions_are_filtered_and_sorted() {
    let rows = vec![
        row("101", "Magazzino", None),
        row("100", "Reception", Some("+390212345678")),
        row("20", "Amministrazione", None),
    ];
    let numbers = |rows: Vec<ExtensionRow>| -> Vec<String> {
        rows.into_iter().map(|row| row.number).collect()
    };
    assert_eq!(
        numbers(visible_extensions(&rows, "", Sort::from_query(None))),
        ["20", "100", "101"]
    );
    assert_eq!(
        numbers(visible_extensions(
            &rows,
            "",
            Sort::from_query(Some("numero-desc"))
        )),
        ["101", "100", "20"]
    );
    assert_eq!(
        numbers(visible_extensions(
            &rows,
            "",
            Sort::from_query(Some("nome"))
        )),
        ["20", "101", "100"]
    );
    // Anche il CallerID è cercato.
    assert_eq!(
        numbers(visible_extensions(&rows, "0212", Sort::from_query(None))),
        ["100"]
    );
    assert!(visible_extensions(&rows, "nessuno", Sort::from_query(None)).is_empty());
}

#[test]
fn queues_are_searched_by_strategy_and_member() {
    let rows = vec![
        QueueRow {
            number: "500".to_string(),
            display_name: "Assistenza".to_string(),
            strategy: Strategy::RingAll,
            members: vec!["100".to_string(), "101".to_string()],
        },
        QueueRow {
            number: "501".to_string(),
            display_name: "Vendite".to_string(),
            strategy: Strategy::Random,
            members: vec![],
        },
    ];
    let numbers = |query: &str| -> Vec<String> {
        visible_queues(&rows, query, Sort::from_query(None))
            .into_iter()
            .map(|row| row.number)
            .collect()
    };
    assert_eq!(numbers("casuale"), ["501"]);
    assert_eq!(numbers("101"), ["500"]);
    assert_eq!(numbers(""), ["500", "501"]);
}

#[test]
fn counts_are_in_italian() {
    assert_eq!(count_label(0, "interno", "interni"), "0 interni");
    assert_eq!(count_label(1, "interno", "interni"), "1 interno");
    assert_eq!(count_label(3, "coda", "code"), "3 code");
    assert_eq!(shown_label(3, 3, "interno", "interni"), "3 interni");
    assert_eq!(shown_label(1, 3, "interno", "interni"), "1 di 3 interni");
    assert_eq!(members_preview(&[]), "Nessun membro");
    let many: Vec<String> = (100..107).map(|n| n.to_string()).collect();
    assert_eq!(members_preview(&many[..1]), "1 interno: 100");
    assert_eq!(
        members_preview(&many),
        "7 interni: 100, 101, 102, 103, 104, …"
    );
}

#[test]
fn url_notices_accept_only_identifiers() {
    assert_eq!(notice_identifier(Some("101".into())), Some("101".into()));
    assert_eq!(
        notice_identifier(Some("sede_2".into())),
        Some("sede_2".into())
    );
    for forged in ["", "Chiama il 555", "<b>", "a/b", &"x".repeat(65)] {
        assert_eq!(
            notice_identifier(Some(forged.to_string())),
            None,
            "{forged}"
        );
    }
    assert_eq!(notice_identifier(None), None);
    assert_eq!(encode_query("via roma"), "via%20roma");
    assert_eq!(encode_query("città&x"), "citt%C3%A0%26x");
}

#[test]
fn members_travel_as_a_comma_separated_field() {
    assert_eq!(parse_members(""), Vec::<String>::new());
    assert_eq!(parse_members(" 100, 101 ,,100,"), ["100", "101"]);
    let members = vec!["100".to_string(), "101".to_string()];
    assert_eq!(parse_members(&join_members(&members)), members);
    // Un valore che non è un identificatore resta tale: lo rifiuta il server.
    assert_eq!(parse_members("1 0"), ["1 0"]);
}

#[test]
fn every_strategy_has_a_value_a_label_and_a_description() {
    for strategy in Strategy::ALL {
        assert_eq!(Strategy::from_value(strategy.value()), Some(strategy));
        assert!(!strategy.label().is_empty());
        assert!(strategy.description().len() > 30, "{strategy:?}");
    }
    assert_eq!(Strategy::RingAll.value(), "ring_all");
    assert_eq!(Strategy::LeastRecent.value(), "least_recent");
    assert_eq!(Strategy::from_value("RingAll"), None);
}

#[test]
fn field_errors_go_next_to_their_field() {
    let error = Some(ManageError::at("outbound_caller_id", INVALID_CALLER_ID));
    assert_eq!(
        field_error(error.clone(), "outbound_caller_id").as_deref(),
        Some(INVALID_CALLER_ID)
    );
    assert_eq!(field_error(error.clone(), "number"), None);
    assert_eq!(
        general_error(error, &["number", "outbound_caller_id"]),
        None
    );
    // Senza campo, o con un campo che il modulo non ha: in cima.
    let general = ManageError::general(DUPLICATE_EXTENSION);
    assert_eq!(
        general_error(Some(general.clone()), &["number"]),
        Some(general)
    );
    let other = ManageError::at("trunk", DUPLICATE_EXTENSION);
    assert_eq!(general_error(Some(other.clone()), &["number"]), Some(other));
    // Un testo fuori elenco non arriva mai alla pagina.
    let forged = ManageError::at("number", "Chiama il 555");
    assert_eq!(field_error(Some(forged.clone()), "number"), None);
    assert_eq!(
        general_error(Some(forged), &["number"]),
        Some(ManageError::general(SERVICE_UNAVAILABLE))
    );
}

fn credentials() -> SipCredentials {
    SipCredentials {
        number: "100".to_string(),
        display_name: "Reception".to_string(),
        sip_username: "acme-100".to_string(),
        sip_password: "s3greta-sip".to_string(),
        sip_server: Some("pbx.example.it".to_string()),
        sip_port: 5060,
    }
}

#[test]
fn sip_credentials_debug_hides_the_password() {
    let debug = format!("{:?}", credentials());
    assert!(!debug.contains("s3greta-sip"), "{debug}");
    assert!(debug.contains("acme-100"), "{debug}");
}

#[test]
fn credentials_panel_warns_and_offers_copy() {
    let html =
        Owner::new().with(|| view! { <CredentialsPanel credentials=credentials() /> }.to_html());
    for expected in [
        "data-name=\"SipCredentials\"",
        "Copia ora la password",
        "non verrà più mostrata",
        "s3greta-sip",
        "acme-100",
        "pbx.example.it",
        "5060 (UDP o TCP)",
        "data-copy-target=\"sip-password\"",
        "data-copy-target=\"sip-all\"",
        "Copia tutte le credenziali",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

#[test]
fn registered_count_agrees_in_number() {
    assert_eq!(registered_label(0, 3), "0 registrati su 3");
    assert_eq!(registered_label(1, 3), "1 registrato su 3");
    assert_eq!(registered_label(2, 3), "2 registrati su 3");
}
