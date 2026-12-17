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
        transport: "udp".to_string(),
        encryption: "nessuna".to_string(),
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
        destination_priority: None,
        external_class: None,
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
        transport: "udp".to_string(),
        encryption: "nessuna".to_string(),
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
        transport: "udp".to_string(),
        encryption: "nessuna".to_string(),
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

// --- Pagine di trunk e trunk IP (Task 8) --------------------------------------

use leptos::prelude::*;
use yggdrasil_ui::pages::platform_trunks::PlatformTrunkSections;
use yggdrasil_ui::pages::trunks::{TrunkEditor, TrunkGrid};
use yggdrasil_ui::server::{
    AccessLevel, CurrentUser, IpApproval, ManageError, Permissions, PlatformTrunkRow, TrunkDetail,
    TrunkList, TrunkUsage,
};

fn ssr(render: impl FnOnce() -> String + 'static) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(render)
}

/// Pagina `url` dentro la shell (amministratore con `Scrittura` su tutto).
fn page(url: &str) -> String {
    let _ = any_spawner::Executor::init_tokio();
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    let url = url.to_string();
    yggdrasil_ui::render_ssr(move || {
        provide_context(yggdrasil_ui::server::StatusBackend {
            tenant_system_status: |_| Box::pin(std::future::pending()),
            platform_system_status: || Box::pin(std::future::pending()),
        });
        provide_context(leptos_router::location::RequestUrl::new(&url));
        provide_context(CurrentUser {
            name: "mrossi".to_string(),
        });
        provide_context(Permissions::all(AccessLevel::Scrittura));
        yggdrasil_ui::shell(options).to_html()
    })
}

fn with_level(level: AccessLevel, render: impl FnOnce() -> AnyView + 'static) -> String {
    ssr(move || {
        provide_context(Permissions::all(level));
        render().to_html()
    })
}

/// Il primo elemento con `data-name="{name}"`, fino alla fine dell'HTML.
fn from_marker<'a>(html: &'a str, name: &str) -> &'a str {
    let marker = format!("data-name=\"{name}\"");
    let at = html
        .find(&marker)
        .unwrap_or_else(|| panic!("{marker}: {html}"));
    let start = html[..at].rfind('<').unwrap_or(0);
    &html[start..]
}

fn assert_no_native_controls(html: &str) {
    for (at, _) in html.match_indices("<select") {
        let tag = &html[at..at + html[at..].find('>').unwrap()];
        assert!(
            tag.contains("data-name=\"SelectNativeRoot\""),
            "select nativo: {tag}"
        );
    }
    assert!(!html.contains("type=\"checkbox\""), "{html}");
    assert!(!html.contains("type=\"radio\""), "{html}");
}

fn assert_edit_header(html: &str, title: &str, form: &str, list: &str) {
    let header = from_marker(html, "EditPageHeader");
    assert!(
        header.contains(&format!(">{title}</h1>")),
        "{title}: {header}"
    );
    assert!(header.contains(&format!("form=\"{form}\"")), "{header}");
    assert!(header.contains("type=\"submit\""), "{header}");
    assert!(header.contains(">Salva<"), "{header}");
    assert!(header.contains("bg-primary"), "{header}");
    assert!(header.contains(&format!("href=\"{list}\"")), "{header}");
    assert!(header.contains(">Annulla<"), "{header}");
    assert!(
        html.contains(&format!("id=\"{form}\"")),
        "modulo {form}: {html}"
    );
}

#[tokio::test]
async fn trunk_list_uses_list_grid_with_states_as_badges() {
    let html = with_level(AccessLevel::Scrittura, || {
        let list = TrunkList {
            rows: vec![
                trunk(
                    "sede",
                    "Sede",
                    TrunkMode::Registration,
                    TrunkStatus::Registration(RegistrationState::Registered),
                ),
                trunk(
                    "operatore",
                    "Operatore",
                    TrunkMode::Ip,
                    TrunkStatus::Pending,
                ),
            ],
            registration_available: true,
        };
        view! {
            <TrunkGrid
                list=Signal::stored(Some(list))
                search=RwSignal::new(String::new())
                sort=RwSignal::new(Sort::from_query(None))
                tenant="acme".to_string()
            />
        }
        .into_any()
    });
    for expected in [
        "data-name=\"ListGrid\"",
        "data-key=\"sede\"",
        "data-key=\"operatore\"",
        "203.0.113.10:5060",
        "Con registrazione",
        "href=\"/acme/admin/trunks/sede\" rel=\"external\"",
        "data-name=\"RowEditButton\"",
        "Cerca per nome, host, autenticazione o stato",
        "2 trunk",
        // Un trunk per IP in attesa: l'avviso sopra la griglia.
        "in attesa di approvazione della piattaforma",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Lo stato è un Badge del registro, anche per l'approvazione.
    let state = &html[..html.find(">In attesa di approvazione<").unwrap()];
    let tag = &state[state.rfind('<').unwrap()..];
    assert!(tag.contains("data-name=\"Badge\""), "{tag}");
}

fn trunk_detail() -> TrunkDetail {
    TrunkDetail {
        transport: "udp".to_string(),
        encryption: "nessuna".to_string(),
        accepts_foreign_cli: false,
        name: "sede".to_string(),
        display_name: "Sede".to_string(),
        host: "sip.example.it".to_string(),
        port: 5060,
        auth_mode: TrunkMode::Registration,
        username: "utente".to_string(),
        caller_id: Some("+390212345678".to_string()),
        status: TrunkStatus::Registration(RegistrationState::Registered),
        rejection_reason: None,
        password_set: true,
        used_by: Some(TrunkUsage::default()),
    }
}

fn trunk_editor(level: AccessLevel) -> String {
    with_level(level, move || {
        let can_write = level >= AccessLevel::Scrittura;
        view! {
            <TrunkEditor
                detail=trunk_detail()
                blockers=can_write.then(|| Ok::<TrunkUsage, ManageError>(TrunkUsage::default()))
                tenant="acme".to_string()
            />
        }
        .into_any()
    })
}

#[tokio::test]
async fn trunk_edit_page_uses_registry_controls() {
    let html = trunk_editor(AccessLevel::Scrittura);
    assert_edit_header(
        &html,
        "Modifica trunk sede",
        "trunk-form",
        "/acme/admin/trunks",
    );
    for expected in [
        "Sede",
        "data-name=\"Field\"",
        "md:grid-cols-2",
        // Autenticazione: RadioGroup del registro, il valore nel campo di sempre.
        "data-name=\"RadioGroup\"",
        "data-name=\"RadioGroupItem\"",
        "type=\"hidden\" name=\"auth_mode\" value=\"registration\"",
        "Per indirizzo IP",
        "name=\"host\"",
        "value=\"sip.example.it\"",
        "name=\"password\"",
        "Lascia vuoto per non cambiarla",
        "Rotte che usano il trunk",
        "id=\"elimina\"",
        "Elimina trunk",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Salva modifiche"), "{html}");
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn trunk_page_is_read_only_without_write() {
    let html = trunk_editor(AccessLevel::Lettura);
    assert!(html.contains(">Trunk sede</h1>"), "{html}");
    for absent in [
        "data-name=\"EditPageHeader\"",
        "name=\"host\"",
        "Elimina trunk",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    assert!(html.contains("sip.example.it:5060"), "{html}");
}

#[tokio::test]
async fn new_trunk_page_has_the_edit_header() {
    let html = page("/acme/admin/trunks/new");
    assert_edit_header(&html, "Nuovo trunk", "trunk-form", "/acme/admin/trunks");
    assert!(
        html.contains("aria-current=\"page\" class=\"font-normal text-foreground\">Nuovo<"),
        "{html}"
    );
    for expected in [
        "data-name=\"RadioGroup\"",
        "type=\"hidden\" name=\"auth_mode\" value=\"registration\"",
        "name=\"name\"",
        "value=\"5060\"",
        "md:grid-cols-2",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert_no_native_controls(&html);
}

fn ip_row(name: &str, approval: IpApproval) -> PlatformTrunkRow {
    PlatformTrunkRow {
        tenant: "acme".to_string(),
        name: name.to_string(),
        display_name: format!("Trunk {name}"),
        host: "203.0.113.10".to_string(),
        port: 5060,
        approval,
        reason: None,
        created_unix: 1_700_000_000,
        holders: Vec::new(),
    }
}

fn platform_sections(query: &str) -> String {
    let query = query.to_string();
    ssr(move || {
        let rows = vec![
            ip_row("operatore", IpApproval::Pending),
            ip_row("vecchio", IpApproval::Rejected),
        ];
        view! { <PlatformTrunkSections rows=rows search=RwSignal::new(query) /> }.to_html()
    })
}

#[tokio::test]
async fn platform_trunks_use_list_grids_with_the_dialogs_in_the_rows() {
    let html = platform_sections("");
    // Una griglia per ogni stato con trunk, lo stato vuoto per gli altri.
    assert_eq!(html.matches("data-name=\"ListGrid\"").count(), 2, "{html}");
    assert!(html.contains("Nessun trunk approvato"), "{html}");
    for expected in [
        "data-key=\"acme/operatore\"",
        "data-key=\"acme/vecchio\"",
        "203.0.113.10:5060",
        "Approva",
        "Rifiuta",
        "name=\"reason\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // I dialoghi delle azioni sono nell'HTML del server, nelle righe.
    let body = from_marker(&html, "GridBody");
    assert!(body.contains("data-name=\"AlertDialogBody\""), "{body}");
    assert!(!body.contains("data-name=\"DropdownMenu\""), "{body}");
}

#[tokio::test]
async fn platform_search_hides_rows_without_recreating_them() {
    let html = platform_sections("zzz");
    // Le righe restano (con i loro dialoghi), nascoste.
    let row = from_marker(&html, "GridBody");
    let row = &row[row.find("data-key=\"acme/operatore\"").unwrap()..];
    let tag = &row[..row.find('>').unwrap()];
    assert!(html.contains("data-key=\"acme/operatore\""), "{html}");
    assert!(tag.contains("hidden"), "{tag}");
    assert!(html.contains("Nessun trunk corrisponde a «zzz»."), "{html}");
}

// --- Pagine delle rotte (Task 9) ----------------------------------------------

use yggdrasil_ui::pages::inbound_routes::{InboundGrid, InboundRouteEditor, InboundRouteNewForm};
use yggdrasil_ui::pages::outbound_routes::{
    OutboundGrid, OutboundRouteEditor, OutboundRouteNewForm,
};
use yggdrasil_ui::server::{
    DestinationOption, InboundFormOptions, InboundRouteList, OutboundFormOptions,
    OutboundRouteDetail, OutboundRouteList, OutboundRouteMove, TrunkOption,
};

fn trunk_options() -> Vec<TrunkOption> {
    vec![
        TrunkOption {
            name: "operatore".to_string(),
            display_name: "Operatore".to_string(),
            state: RouteTrunkState::Pending,
        },
        TrunkOption {
            name: "sede".to_string(),
            display_name: "Sede".to_string(),
            state: RouteTrunkState::Active,
        },
    ]
}

fn outbound_list() -> OutboundRouteList {
    let mut mobile = outbound(
        "mobile",
        20,
        "_3X.",
        0,
        "+39",
        Some(RouteTrunkState::Pending),
    );
    mobile.trunk = "operatore".to_string();
    mobile.caller_id = Some("+390212345678".to_string());
    OutboundRouteList {
        rows: vec![
            outbound(
                "nazionali",
                10,
                "_0X.",
                0,
                "",
                Some(RouteTrunkState::Active),
            ),
            mobile,
        ],
        trunks_visible: true,
        extension_numbers: vec!["100".to_string()],
        queue_numbers: Vec::new(),
    }
}

fn outbound_grid(level: AccessLevel, query: &str) -> String {
    let query = query.to_string();
    with_level(level, move || {
        let moves = ServerAction::<OutboundRouteMove>::new();
        view! {
            <OutboundGrid
                list=Signal::stored(Some(outbound_list()))
                search=RwSignal::new(query)
                tenant="acme".to_string()
                moves=moves
            />
        }
        .into_any()
    })
}

#[tokio::test]
async fn outbound_list_uses_list_grid_in_evaluation_order() {
    let html = outbound_grid(AccessLevel::Scrittura, "");
    for expected in [
        "data-name=\"ListGrid\"",
        "aria-label=\"Rotte in uscita\"",
        "data-key=\"nazionali\"",
        "data-key=\"mobile\"",
        "href=\"/acme/admin/outbound-routes/mobile\" rel=\"external\"",
        "data-name=\"RowEditButton\"",
        "aria-label=\"Sposta mobile più in alto\"",
        "aria-label=\"Sposta nazionali più in basso\"",
        "aggiunge +39",
        "nessuna modifica",
        "+390212345678",
        "href=\"/acme/admin/trunks/operatore\"",
        // Trunk non attivo: avviso nella cella (icona e testo per i lettori
        // di schermo) e riepilogo sopra la griglia.
        "data-name=\"TrunkWarning\"",
        "Il trunk operatore è in attesa di approvazione: la rotta non instrada chiamate.",
        "1 rotta usa un trunk non attivo",
        "Cerca per nome, pattern o trunk",
        "2 rotte",
        "Prova un numero",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Nell'ordine di valutazione, con la posizione.
    let body = from_marker(&html, "GridBody");
    let first = body.find("data-key=\"nazionali\"").unwrap();
    let second = body.find("data-key=\"mobile\"").unwrap();
    assert!(first < second, "{body}");
    // Niente menu né frecce di testo nelle righe.
    assert!(!body.contains("data-name=\"DropdownMenu\""), "{body}");
    assert!(!body.contains(">↑<"), "{body}");
    assert!(!html.contains("<table"), "{html}");
}

#[tokio::test]
async fn outbound_list_without_write_has_no_move_buttons() {
    let html = outbound_grid(AccessLevel::Lettura, "");
    assert!(html.contains("data-name=\"RowEditButton\""), "{html}");
    assert!(!html.contains("Sposta mobile"), "{html}");
    let html = outbound_grid(AccessLevel::Elenco, "");
    assert!(
        !html.contains("href=\"/acme/admin/outbound-routes/mobile\""),
        "{html}"
    );
    assert!(!html.contains("data-name=\"RowEditButton\""), "{html}");
}

#[tokio::test]
async fn outbound_search_without_results_offers_to_clear_it() {
    let html = outbound_grid(AccessLevel::Scrittura, "zzz");
    assert!(
        html.contains("Nessuna rotta corrisponde a «zzz»."),
        "{html}"
    );
    assert!(html.contains("Cancella la ricerca"), "{html}");
    assert!(html.contains("0 di 2 rotte"), "{html}");
}

fn outbound_detail() -> OutboundRouteDetail {
    let mut route = outbound(
        "mobile",
        20,
        "_3X.",
        1,
        "+39",
        Some(RouteTrunkState::Pending),
    );
    route.trunk = "operatore".to_string();
    OutboundRouteDetail {
        route,
        position: 2,
        total: 3,
    }
}

fn outbound_editor(level: AccessLevel) -> String {
    with_level(level, move || {
        let options = (level >= AccessLevel::Scrittura).then(|| {
            Ok::<OutboundFormOptions, ManageError>(OutboundFormOptions {
                trunks: Some(trunk_options()),
                next_priority: 40,
            })
        });
        view! { <OutboundRouteEditor detail=outbound_detail() options=options tenant="acme".to_string() /> }
            .into_any()
    })
}

#[tokio::test]
async fn outbound_edit_page_uses_registry_controls_and_the_preview() {
    let html = outbound_editor(AccessLevel::Scrittura);
    assert_edit_header(
        &html,
        "Modifica rotta in uscita mobile",
        "outbound-route-form",
        "/acme/admin/outbound-routes",
    );
    for expected in [
        "data-name=\"Field\"",
        "md:grid-cols-2",
        "type=\"hidden\" name=\"name\" value=\"mobile\"",
        "name=\"pattern\"",
        "value=\"_3X.\"",
        "name=\"strip\"",
        "name=\"prepend\"",
        "name=\"priority\"",
        "name=\"caller_id\"",
        // Trunk: SelectNative con lo stato di ciascuno.
        "data-name=\"SelectNativeRoot\"",
        "name=\"trunk\"",
        "<option value=\"operatore\" selected",
        "operatore · Operatore (in attesa di approvazione)",
        // Aiuto sui pattern a richiesta (Collapsible del registro).
        "data-name=\"PatternHelp\"",
        "data-name=\"Collapsible\"",
        "Come si scrive un pattern",
        // Anteprima in una scheda accanto al modulo.
        "data-name=\"RoutePreview\"",
        "Numero di prova",
        "id=\"route-preview-number\"",
        "Posizione 2 di 3 nell'ordine di valutazione (priorità 20).",
        "data-name=\"TrunkWarning\"",
        "id=\"elimina\"",
        "Elimina rotta",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Salva modifiche"), "{html}");
    assert!(!html.contains("<details"), "{html}");
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn outbound_route_page_is_read_only_without_write() {
    let html = outbound_editor(AccessLevel::Lettura);
    assert!(html.contains(">Rotta in uscita mobile</h1>"), "{html}");
    for expected in ["_3X.", "data-name=\"RoutePreview\"", "Numero di prova"] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    for absent in [
        "data-name=\"EditPageHeader\"",
        "name=\"pattern\"",
        "Elimina rotta",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
}

#[tokio::test]
async fn new_outbound_route_form_has_the_edit_header() {
    let html = with_level(AccessLevel::Scrittura, || {
        let options = OutboundFormOptions {
            trunks: Some(trunk_options()),
            next_priority: 40,
        };
        view! { <OutboundRouteNewForm options=options tenant="acme".to_string() /> }.into_any()
    });
    assert_edit_header(
        &html,
        "Nuova rotta in uscita",
        "outbound-route-form",
        "/acme/admin/outbound-routes",
    );
    for expected in [
        "name=\"name\"",
        "value=\"40\"",
        // Senza trunk attuale: il primo attivo.
        "<option value=\"sede\" selected",
        "data-name=\"RoutePreview\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Crea rotta"), "{html}");
    assert_no_native_controls(&html);
}

fn inbound_list() -> InboundRouteList {
    let row = |name: &str, did: &str, kind: DestinationType, number: &str| InboundRouteRow {
        destination_priority: None,
        external_class: None,
        name: name.to_string(),
        trunk: "operatore".to_string(),
        did: did.to_string(),
        destination_type: kind,
        destination_number: number.to_string(),
        trunk_state: Some(RouteTrunkState::Pending),
    };
    InboundRouteList {
        rows: vec![
            row("centralino", "any", DestinationType::Queue, "500"),
            row(
                "diretto",
                "+390212345678",
                DestinationType::Extension,
                "100",
            ),
        ],
        trunks_visible: true,
    }
}

#[tokio::test]
async fn inbound_list_uses_list_grid_with_destinations() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! {
            <InboundGrid
                list=Signal::stored(Some(inbound_list()))
                search=RwSignal::new(String::new())
                sort=RwSignal::new(Sort::from_query(None))
                tenant="acme".to_string()
            />
        }
        .into_any()
    });
    for expected in [
        "data-name=\"ListGrid\"",
        "aria-label=\"Rotte in entrata\"",
        "data-key=\"centralino\"",
        "data-key=\"diretto\"",
        "href=\"/acme/admin/inbound-routes/centralino\" rel=\"external\"",
        "data-name=\"RowEditButton\"",
        "Qualsiasi numero",
        "+390212345678",
        "Coda 500",
        "href=\"/acme/admin/queues/500\"",
        "Interno 100",
        "data-name=\"TrunkWarning\"",
        "Il trunk operatore è in attesa di approvazione: la rotta non instrada chiamate.",
        "2 rotte usano un trunk non attivo",
        "Cerca per nome, trunk, numero o destinazione",
        // Ordinamento del server per nome e per trunk.
        "ordine=",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("<table"), "{html}");
}

fn inbound_route() -> InboundRouteRow {
    InboundRouteRow {
        destination_priority: None,
        external_class: None,
        name: "centralino".to_string(),
        trunk: "sede".to_string(),
        did: "+390212345678".to_string(),
        destination_type: DestinationType::Queue,
        destination_number: "500".to_string(),
        trunk_state: Some(RouteTrunkState::Active),
    }
}

fn inbound_options() -> InboundFormOptions {
    InboundFormOptions {
        trunks: Some(trunk_options()),
        // Ruling 10 del pezzo 3: le scelte del costruttore comune.
        choices: yggdrasil_ui::server::DestinationChoices {
            extensions: Some(vec![DestinationOption {
                number: "100".to_string(),
                display_name: "Reception".to_string(),
            }]),
            queues: Some(vec![DestinationOption {
                number: "500".to_string(),
                display_name: "Assistenza".to_string(),
            }]),
            ..Default::default()
        },
    }
}

fn inbound_editor(level: AccessLevel) -> String {
    with_level(level, move || {
        let options = (level >= AccessLevel::Scrittura)
            .then(|| Ok::<InboundFormOptions, ManageError>(inbound_options()));
        view! { <InboundRouteEditor route=inbound_route() options=options tenant="acme".to_string() /> }
            .into_any()
    })
}

#[tokio::test]
async fn inbound_edit_page_uses_registry_controls() {
    let html = inbound_editor(AccessLevel::Scrittura);
    assert_edit_header(
        &html,
        "Modifica rotta in entrata centralino",
        "inbound-route-form",
        "/acme/admin/inbound-routes",
    );
    for expected in [
        "data-name=\"Field\"",
        "md:grid-cols-2",
        "type=\"hidden\" name=\"name\" value=\"centralino\"",
        "<option value=\"sede\" selected",
        // Numero chiamato: Switch del registro, valore nel campo di sempre.
        "data-name=\"Switch\"",
        "Qualsiasi numero",
        "type=\"hidden\" name=\"did\" value=\"+390212345678\"",
        "value=\"+390212345678\"",
        // Destinazione: tipo e numero con SelectNative.
        "id=\"field-destination-type\"",
        "name=\"destination_type\"",
        "<option value=\"queue\" selected",
        "id=\"field-destination-target\"",
        "<option value=\"500\" selected",
        "500 · Assistenza",
        "type=\"hidden\" name=\"destination_number\" value=\"500\"",
        "id=\"elimina\"",
        "Elimina rotta",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Salva modifiche"), "{html}");
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn inbound_route_page_is_read_only_without_write() {
    let html = inbound_editor(AccessLevel::Lettura);
    assert!(html.contains(">Rotta in entrata centralino</h1>"), "{html}");
    assert!(html.contains("Coda 500"), "{html}");
    for absent in [
        "data-name=\"EditPageHeader\"",
        "name=\"did\"",
        "Elimina rotta",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
}

#[tokio::test]
async fn new_inbound_route_form_has_the_edit_header() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! { <InboundRouteNewForm options=inbound_options() tenant="acme".to_string() /> }
            .into_any()
    });
    assert_edit_header(
        &html,
        "Nuova rotta in entrata",
        "inbound-route-form",
        "/acme/admin/inbound-routes",
    );
    for expected in [
        "name=\"name\"",
        "data-name=\"Switch\"",
        "aria-checked=\"true\"",
        "type=\"hidden\" name=\"did\" value=\"any\"",
        "<option value=\"extension\" selected",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Crea rotta"), "{html}");
    assert_no_native_controls(&html);
}

/// Un trunk salvato con TLS e cifratura passato a UDP invia «nessuna»: il
/// valore salvato non deve bloccare il salvataggio (i radio sono
/// disabilitati e l'utente non potrebbe correggerlo).
#[tokio::test]
async fn encryption_of_a_trunk_without_tls_is_sent_as_none() {
    let editor = |transport: &str| {
        let mut detail = trunk_detail();
        detail.transport = transport.to_string();
        detail.encryption = "preferita".to_string();
        with_level(AccessLevel::Scrittura, move || {
            view! {
                <TrunkEditor
                    detail=detail
                    blockers=Some(Ok::<TrunkUsage, ManageError>(TrunkUsage::default()))
                    tenant="acme".to_string()
                    tls_available=true
                />
            }
            .into_any()
        })
    };
    let hidden = |html: &str| -> String {
        let at = html.find("name=\"encryption\"").expect("campo cifratura");
        let tag = &html[html[..at].rfind('<').unwrap()..at + html[at..].find('>').unwrap()];
        tag.to_string()
    };
    let udp = hidden(&editor("udp"));
    assert!(udp.contains("value=\"nessuna\""), "{udp}");
    let tls = hidden(&editor("tls"));
    assert!(tls.contains("value=\"preferita\""), "{tls}");
}
