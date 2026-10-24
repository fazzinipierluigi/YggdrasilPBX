//! Pagine di trunk e rotte: anteprima della rotta con la stessa regola del
//! dialplan (pattern di Asterisk, `${EXTEN:strip}`, `FILTER`, prefisso),
//! descrizione dei pattern e della trasformazione, prova di un numero
//! sull'elenco delle rotte (rotte con trunk non attivo saltate), ricerca
//! negli elenchi, password del trunk oscurata in `Debug`.

use yggdrasil_ui::pages::inbound_routes::{destination_value, did_label, visible_inbound_routes};
use yggdrasil_ui::pages::manage::Sort;
use yggdrasil_ui::pages::outbound_routes::{dialed_number, test_number, visible_outbound_routes};
use yggdrasil_ui::pages::trunks::visible_trunks;
use yggdrasil_ui::route_preview::{
    describe_pattern, parse_strip, pattern_matches, route_preview, transformation_label,
};
use yggdrasil_ui::server::{
    DestinationType, INVALID_NAME, InboundRouteRow, OutboundRouteRow, RegistrationState,
    RouteTrunkState, TrunkInput, TrunkMode, TrunkRow, TrunkStatus,
};

/// Tabella dei casi: pattern, cifre tolte, prefisso, numero composto,
/// numero che esce sul trunk (`None`: il pattern non lo prende).
const CASES: &[(&str, u8, &str, &str, Option<&str>)] = &[
    // Nazionali: 0 poi almeno due caratteri.
    ("_0X.", 0, "", "0212345678", Some("0212345678")),
    ("_0X.", 1, "+39", "0212345678", Some("+39212345678")),
    ("_0X.", 0, "", "02", None),
    ("_0X.", 0, "", "0", None),
    ("_0X.", 0, "", "3331234567", None),
    // Internazionali: 00 tolto, + aggiunto.
    ("_00X.", 2, "+", "00442071234567", Some("+442071234567")),
    ("_00X.", 2, "+", "0212345678", None),
    // N: 2-9; X: 0-9; lunghezza esatta.
    ("_NXX", 0, "", "212", Some("212")),
    ("_NXX", 0, "", "112", None),
    ("_NXX", 0, "", "21", None),
    ("_NXX", 0, "", "2123", None),
    ("_ZXX", 0, "", "112", Some("112")),
    ("_ZXX", 0, "", "012", None),
    // Insiemi e intervalli.
    ("_[2-5]X.", 0, "", "351", Some("351")),
    ("_[2-5]X.", 0, "", "35", None),
    ("_[2-5]X.", 0, "", "651", None),
    ("_[13-5]XX", 0, "", "199", Some("199")),
    ("_[13-5]XX", 0, "", "499", Some("499")),
    ("_[13-5]XX", 0, "", "299", None),
    // `!`: zero o più caratteri.
    ("_0!", 0, "", "0", Some("0")),
    ("_0!", 0, "", "0123", Some("0123")),
    ("_0!", 0, "", "1", None),
    ("_X!", 1, "9", "5", Some("9")),
    // Il trattino fuori dalle parentesi non conta (leggibilità).
    ("_3XX-XXXXXXX", 0, "", "3331234567", Some("3331234567")),
    // Numero esatto, senza `_`.
    ("112", 0, "", "112", Some("112")),
    ("112", 0, "", "1120", None),
    ("*72", 0, "", "*72", Some("*72")),
    // Tolte più cifre di quante ce ne sono: resta il solo prefisso.
    ("_X.", 20, "100", "12345", Some("100")),
    // `FILTER`: quello che non è cifra, `*`, `#` o `+` non esce.
    ("_0.", 0, "", "01&PJSIP/altro-100", Some("01100")),
    ("_X.", 0, "+", "1#2*3", Some("+1#2*3")),
    // Prima `${EXTEN:strip}`, poi `FILTER`: si tolgono i primi caratteri del
    // numero composto, anche quelli che `FILTER` scarterebbe.
    ("_0.", 2, "", "0&12", Some("12")),
    // Non resta nessuna cifra: la pagina lo dice (la chiamata fallirebbe).
    ("_X.", 2, "", "12", Some("")),
];

#[test]
fn the_preview_applies_the_dialplan_rule() {
    for (pattern, strip, prepend, number, expected) in CASES {
        assert_eq!(
            route_preview(pattern, *strip, prepend, number).as_deref(),
            *expected,
            "{pattern} strip={strip} prepend={prepend} numero={number}"
        );
        assert_eq!(
            pattern_matches(pattern, number),
            expected.is_some(),
            "{pattern} {number}"
        );
    }
}

#[test]
fn malformed_patterns_take_nothing() {
    for pattern in ["", "_", "_[2-5", "_[]X"] {
        assert!(!pattern_matches(pattern, "25"), "{pattern}");
        assert_eq!(route_preview(pattern, 0, "", "25"), None, "{pattern}");
    }
}

#[test]
fn the_transformation_reads_in_plain_words() {
    assert_eq!(transformation_label(0, ""), "nessuna modifica");
    assert_eq!(transformation_label(1, ""), "toglie 1 cifra");
    assert_eq!(transformation_label(2, ""), "toglie 2 cifre");
    assert_eq!(transformation_label(0, "39"), "aggiunge 39");
    assert_eq!(
        transformation_label(1, "+39"),
        "toglie 1 cifra, aggiunge +39"
    );
}

#[test]
fn patterns_are_described() {
    assert_eq!(
        describe_pattern("112").as_deref(),
        Some("Esattamente il numero 112.")
    );
    assert_eq!(
        describe_pattern("_0X.").as_deref(),
        Some("La cifra 0, poi una cifra da 0 a 9, poi uno o più caratteri qualsiasi.")
    );
    assert_eq!(
        describe_pattern("_00X.").as_deref(),
        Some("Le cifre 00, poi una cifra da 0 a 9, poi uno o più caratteri qualsiasi.")
    );
    assert_eq!(
        describe_pattern("_NXX").as_deref(),
        Some("Una cifra da 2 a 9, poi 2 cifre da 0 a 9.")
    );
    assert_eq!(
        describe_pattern("_[2-5]Z!").as_deref(),
        Some(
            "Una cifra fra 2, 3, 4 e 5, poi una cifra da 1 a 9, poi qualsiasi seguito (anche nessun carattere)."
        )
    );
    assert_eq!(
        describe_pattern("_[13-5]XX").as_deref(),
        Some("Una cifra fra 1, 3, 4 e 5, poi 2 cifre da 0 a 9.")
    );
    assert_eq!(
        describe_pattern("_[7]X").as_deref(),
        Some("La cifra 7, poi una cifra da 0 a 9.")
    );
    assert_eq!(describe_pattern("_[2-5"), None);
    assert_eq!(describe_pattern(""), None);
}

#[test]
fn strip_is_accepted_only_from_0_to_20() {
    assert_eq!(parse_strip("0"), Some(0));
    assert_eq!(parse_strip(" 20 "), Some(20));
    assert_eq!(parse_strip("21"), None);
    assert_eq!(parse_strip("255"), None);
    assert_eq!(parse_strip("-1"), None);
    assert_eq!(parse_strip("due"), None);
}

#[test]
fn the_dialed_number_ignores_spaces_and_separators() {
    assert_eq!(dialed_number(" 02 1234-5678 "), "0212345678");
    assert_eq!(dialed_number("(02) 1234.567"), "021234567");
    assert_eq!(dialed_number("+39 02/123"), "+3902123");
}

fn outbound(
    name: &str,
    priority: u32,
    pattern: &str,
    strip: u8,
    prepend: &str,
    trunk_state: Option<RouteTrunkState>,
) -> OutboundRouteRow {
    OutboundRouteRow {
        name: name.to_string(),
        priority,
        pattern: pattern.to_string(),
        strip,
        prepend: prepend.to_string(),
        trunk: "sede".to_string(),
        caller_id: None,
        trunk_state,
    }
}

#[test]
fn testing_a_number_finds_the_first_route_that_routes() {
    let routes = vec![
        outbound(
            "emergenze",
            10,
            "_11X",
            0,
            "",
            Some(RouteTrunkState::Active),
        ),
        outbound(
            "mobile",
            20,
            "_3X.",
            0,
            "+39",
            Some(RouteTrunkState::Pending),
        ),
        outbound(
            "nazionali",
            30,
            "_X.",
            1,
            "+39",
            Some(RouteTrunkState::Active),
        ),
    ];
    let result = test_number(&routes, &[], &[], "112");
    assert_eq!(
        result.route,
        Some(("emergenze".to_string(), "112".to_string()))
    );
    assert!(result.skipped.is_empty());
    // La rotta del cellulare lo prenderebbe ma il trunk è in attesa di
    // approvazione: non instrada, passa la successiva.
    let result = test_number(&routes, &[], &[], "3331234567");
    assert_eq!(result.skipped, ["mobile"]);
    assert_eq!(
        result.route,
        Some(("nazionali".to_string(), "+39331234567".to_string()))
    );
    // Stato del trunk non visibile: la rotta si considera.
    let routes = vec![outbound("tutto", 10, "_X.", 0, "", None)];
    assert_eq!(
        test_number(&routes, &[], &[], "55").route,
        Some(("tutto".to_string(), "55".to_string()))
    );
    // `.` vuole almeno un altro carattere; `X` solo una cifra.
    assert_eq!(test_number(&routes, &[], &[], "5").route, None);
    assert_eq!(test_number(&routes, &[], &[], "*5").route, None);
    // Interni e code del tenant hanno la precedenza sulle rotte.
    let extensions = vec!["100".to_string()];
    let queues = vec!["500".to_string()];
    let result = test_number(&routes, &extensions, &queues, "100");
    assert_eq!(
        result.local,
        Some((DestinationType::Extension, "100".to_string()))
    );
    assert_eq!(result.route, None);
    let result = test_number(&routes, &extensions, &queues, "500");
    assert_eq!(
        result.local,
        Some((DestinationType::Queue, "500".to_string()))
    );
    let result = test_number(&routes, &extensions, &queues, "55");
    assert_eq!(result.local, None);
    assert!(result.route.is_some());
}

#[test]
fn outbound_search_keeps_the_priority_order() {
    let routes = vec![
        outbound("zeta", 10, "_0X.", 0, "", None),
        outbound("alfa", 20, "_3X.", 0, "+39", None),
        outbound("mobile_alfa", 30, "_00X.", 0, "", None),
    ];
    let names: Vec<String> = visible_outbound_routes(&routes, "alfa")
        .into_iter()
        .map(|route| route.name)
        .collect();
    assert_eq!(names, ["alfa", "mobile_alfa"]);
    let names: Vec<String> = visible_outbound_routes(&routes, "_0x")
        .into_iter()
        .map(|route| route.name)
        .collect();
    assert_eq!(names, ["zeta"]);
    assert_eq!(visible_outbound_routes(&routes, "").len(), 3);
}

fn trunk(name: &str, display: &str, mode: TrunkMode, status: TrunkStatus) -> TrunkRow {
    TrunkRow {
        name: name.to_string(),
        display_name: display.to_string(),
        host: "203.0.113.10".to_string(),
        port: 5060,
        auth_mode: mode,
        caller_id: None,
        status,
    }
}

#[test]
fn trunks_are_searched_by_name_host_mode_and_state() {
    let rows = vec![
        trunk(
            "sede",
            "Sede",
            TrunkMode::Registration,
            TrunkStatus::Registration(RegistrationState::Registered),
        ),
        trunk("ip_1", "Operatore", TrunkMode::Ip, TrunkStatus::Pending),
        trunk("ip_2", "Backup", TrunkMode::Ip, TrunkStatus::Rejected),
    ];
    let names = |query: &str| -> Vec<String> {
        visible_trunks(&rows, query, Sort::from_query(None))
            .into_iter()
            .map(|row| row.name)
            .collect()
    };
    assert_eq!(names(""), ["ip_1", "ip_2", "sede"]);
    assert_eq!(names("attesa"), ["ip_1"]);
    assert_eq!(names("rifiutato"), ["ip_2"]);
    assert_eq!(names("indirizzo ip"), ["ip_1", "ip_2"]);
    assert_eq!(names("registrato"), ["sede"]);
    let sorted: Vec<String> = visible_trunks(&rows, "", Sort::from_query(Some("nome")))
        .into_iter()
        .map(|row| row.name)
        .collect();
    assert_eq!(sorted, ["ip_2", "ip_1", "sede"]);
}

#[test]
fn trunk_states_say_whether_the_trunk_works() {
    assert_eq!(TrunkStatus::Pending.label(), "In attesa di approvazione");
    assert_eq!(TrunkStatus::Approved.label(), "Approvato");
    assert_eq!(TrunkStatus::Rejected.label(), "Rifiutato");
    assert_eq!(
        TrunkStatus::Registration(RegistrationState::NotRegistered).label(),
        "Non registrato"
    );
    assert!(TrunkStatus::Approved.is_active());
    assert!(TrunkStatus::Registration(RegistrationState::Unavailable).is_active());
    assert!(!TrunkStatus::Pending.is_active());
    assert!(!TrunkStatus::Rejected.is_active());
    assert_eq!(TrunkMode::from_value("ip"), Some(TrunkMode::Ip));
    assert_eq!(
        TrunkMode::from_value("registration"),
        Some(TrunkMode::Registration)
    );
    assert_eq!(TrunkMode::from_value("altro"), None);
    assert!(RouteTrunkState::Active.warning("sede").is_none());
    for state in [
        RouteTrunkState::Pending,
        RouteTrunkState::Rejected,
        RouteTrunkState::Missing,
    ] {
        let warning = state.warning("sede").unwrap();
        assert!(warning.contains("sede"), "{warning}");
        assert!(warning.contains("non instrada"), "{warning}");
    }
}

#[test]
fn the_trunk_password_is_hidden_in_debug() {
    let input = TrunkInput {
        name: "sede".to_string(),
        display_name: "Sede".to_string(),
        host: "sip.example.it".to_string(),
        port: "5060".to_string(),
        auth_mode: "registration".to_string(),
        username: "utente".to_string(),
        password: "SegretoTrunk42".to_string(),
        caller_id: String::new(),
    };
    let debug = format!("{input:?}");
    assert!(!debug.contains("SegretoTrunk42"), "{debug}");
    assert!(debug.contains("utente"), "{debug}");
}

#[test]
fn inbound_routes_show_any_number_and_destinations() {
    assert_eq!(did_label("any"), "Qualsiasi numero");
    assert_eq!(did_label("+390212345678"), "+390212345678");
    assert_eq!(DestinationType::Extension.label(), "Interno");
    assert_eq!(DestinationType::Queue.label(), "Coda");
    assert_eq!(
        DestinationType::from_value("queue"),
        Some(DestinationType::Queue)
    );
    let row = |name: &str, did: &str, kind: DestinationType, number: &str| InboundRouteRow {
        name: name.to_string(),
        trunk: "sede".to_string(),
        did: did.to_string(),
        destination_type: kind,
        destination_number: number.to_string(),
        trunk_state: None,
    };
    let rows = vec![
        row("centralino", "any", DestinationType::Queue, "500"),
        row(
            "diretto",
            "+390212345678",
            DestinationType::Extension,
            "100",
        ),
    ];
    let names = |query: &str| -> Vec<String> {
        visible_inbound_routes(&rows, query, Sort::from_query(None))
            .into_iter()
            .map(|row| row.name)
            .collect()
    };
    assert_eq!(names("qualsiasi"), ["centralino"]);
    assert_eq!(names("coda 500"), ["centralino"]);
    assert_eq!(names("interno"), ["diretto"]);
    assert_eq!(names("0212"), ["diretto"]);
    assert_eq!(names(""), ["centralino", "diretto"]);
}

/// Il numero di destinazione inviato è quello del tipo scelto: cambiare
/// tipo e tornare indietro non perde la scelta fatta.
#[test]
fn the_destination_sent_is_the_one_of_the_chosen_type() {
    assert_eq!(
        destination_value(DestinationType::Extension, "102", "500"),
        "102"
    );
    assert_eq!(
        destination_value(DestinationType::Queue, "102", "500"),
        "500"
    );
    assert_eq!(
        destination_value(DestinationType::Queue, "102", " 501 "),
        "501"
    );
}

#[test]
fn the_name_message_mentions_the_reserved_name() {
    assert!(INVALID_NAME.contains("new"), "{INVALID_NAME}");
}

/// Le struct generate da `#[server]` derivano sempre `Debug`: il campo
/// della password lo oscura (un log della richiesta non la mostra).
#[test]
fn the_trunk_password_is_hidden_in_debug_of_the_server_functions() {
    use yggdrasil_ui::server::{TrunkCreate, TrunkUpdate};
    let create = TrunkCreate {
        tenant: "acme".to_string(),
        name: "sede".to_string(),
        display_name: "Sede".to_string(),
        host: "sip.example.it".to_string(),
        port: "5060".to_string(),
        auth_mode: "registration".to_string(),
        username: "utente".to_string(),
        password: "SegretoTrunk42".to_string().into(),
        caller_id: String::new(),
    };
    let debug = format!("{create:?}");
    assert!(!debug.contains("SegretoTrunk42"), "{debug}");
    assert!(debug.contains("utente"), "{debug}");
    let update = TrunkUpdate {
        tenant: "acme".to_string(),
        name: "sede".to_string(),
        display_name: "Sede".to_string(),
        host: "sip.example.it".to_string(),
        port: "5060".to_string(),
        auth_mode: "registration".to_string(),
        username: "utente".to_string(),
        password: "SegretoTrunk42".to_string().into(),
        caller_id: String::new(),
    };
    let debug = format!("{update:?}");
    assert!(!debug.contains("SegretoTrunk42"), "{debug}");
    assert!(debug.contains("utente"), "{debug}");
}
