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
        encryption: "nessuna".to_string(),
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
    let html = yggdrasil_ui::render_ssr(|| {
        view! { <CredentialsPanel credentials=credentials() /> }.to_html()
    });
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

// --- Kit delle pagine (componenti del registro rust-ui) ----------------------

use std::rc::Rc;
use std::sync::Arc;
use yggdrasil_ui::components::ui::data_grid::SortDirection;
use yggdrasil_ui::pages::PageHeader;
use yggdrasil_ui::pages::manage::{
    CheckField, EditPageHeader, EmptyState, GridColumn, GridSort, ListGrid, Loading, NewButton,
    PaginationBar, ReadOnlyField, RegistrationBadge, RowEditButton, SelectField, SuccessNotice,
    TextField,
};

fn ssr(render: impl FnOnce() -> String + 'static) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(render)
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

#[test]
fn empty_state_uses_empty_with_icon_and_action() {
    let html = ssr(|| {
        view! {
            <EmptyState
                title="Nessun interno"
                description="Crea il primo interno."
                icon=view! { <span id="icona"></span> }.into_any()
                action=Some(view! { <NewButton href="/acme/admin/extensions/new" label="Nuovo interno" /> }.into_any())
            />
        }
        .to_html()
    });
    for expected in [
        "data-name=\"Empty\"",
        "data-name=\"EmptyMedia\"",
        "id=\"icona\"",
        "Nessun interno",
        "Crea il primo interno.",
        "href=\"/acme/admin/extensions/new\"",
        "Nuovo interno",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

#[test]
fn loading_uses_skeleton_with_accessible_text() {
    let html = ssr(|| view! { <Loading /> }.to_html());
    assert_eq!(html.matches("data-name=\"Skeleton\"").count(), 3, "{html}");
    assert!(html.contains("Caricamento…"), "{html}");
    assert!(html.contains("role=\"status\""), "{html}");
}

#[test]
fn text_field_uses_field_with_description_and_error() {
    let html = ssr(|| {
        let error = Signal::stored(Some(ManageError::at(
            "outbound_caller_id",
            INVALID_CALLER_ID,
        )));
        view! {
            <TextField
                name="outbound_caller_id"
                label="CallerID in uscita"
                hint="Cifre e +."
                error=error
            />
        }
        .to_html()
    });
    for expected in [
        "data-name=\"Field\"",
        "data-slot=\"field-label\"",
        "data-name=\"FieldDescription\"",
        "data-slot=\"field-error\"",
        "name=\"outbound_caller_id\"",
        "aria-invalid=\"true\"",
        "(facoltativo)",
        "Cifre e +.",
        INVALID_CALLER_ID,
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let read_only = ssr(|| {
        view! { <ReadOnlyField label="Numero" value="100" hint="Non si può cambiare." /> }.to_html()
    });
    for expected in [
        "data-name=\"Field\"",
        "readonly",
        "value=\"100\"",
        "Non si può cambiare.",
    ] {
        assert!(read_only.contains(expected), "{expected}: {read_only}");
    }
}

#[test]
fn select_field_uses_select_native_with_name_and_selection() {
    let html = ssr(|| {
        view! {
            <SelectField
                name="x"
                label="Paese"
                options=vec![
                    ("FR".to_string(), "Francia".to_string()),
                    ("IT".to_string(), "Italia".to_string()),
                ]
                selected="IT".to_string()
                error=Some("Paese non valido.".to_string())
            />
        }
        .to_html()
    });
    let select = from_marker(&html, "SelectNativeRoot");
    let tag = &select[..select.find('>').unwrap()];
    assert!(tag.contains("name=\"x\""), "{tag}");
    assert!(html.contains("<option value=\"IT\" selected"), "{html}");
    assert!(!html.contains("<option value=\"FR\" selected"), "{html}");
    assert!(html.contains("data-slot=\"field-error\""), "{html}");
    assert!(html.contains("Paese non valido."), "{html}");
}

#[test]
fn check_field_uses_switch_and_a_hidden_input() {
    let html = ssr(|| {
        view! {
            <CheckField
                name="mask_external_names"
                label="Censura il nome degli esterni"
                description="Spiegazione."
                checked=true
            />
        }
        .to_html()
    });
    assert!(html.contains("data-name=\"Switch\""), "{html}");
    assert!(html.contains("aria-checked=\"true\""), "{html}");
    assert!(
        html.contains("type=\"hidden\" name=\"mask_external_names\" value=\"true\""),
        "{html}"
    );
    assert!(html.contains("Spiegazione."), "{html}");
    let off =
        ssr(|| view! { <CheckField name="m" label="L" description="D" checked=false /> }.to_html());
    assert!(
        off.contains("type=\"hidden\" name=\"m\" value=\"false\""),
        "{off}"
    );
}

#[test]
fn registration_badge_uses_badge() {
    let html =
        ssr(|| view! { <RegistrationBadge state=RegistrationState::Registered /> }.to_html());
    assert!(html.contains("data-name=\"Badge\""), "{html}");
    assert!(
        html.contains(RegistrationState::Registered.label()),
        "{html}"
    );
}

#[test]
fn success_notice_shows_an_alert_and_a_toast() {
    let html = ssr(|| view! { <SuccessNotice message="Interno 100 eliminato." /> }.to_html());
    assert!(html.contains("data-name=\"Alert\""), "{html}");
    assert!(html.contains("data-name=\"SonnerTrigger\""), "{html}");
    assert!(
        html.contains("data-toast-title=\"Interno 100 eliminato.\""),
        "{html}"
    );
    // Il pulsante nascosto del toast non invia il modulo che lo contiene.
    assert!(html.contains("type=\"button\""), "{html}");
    // Il toast parte da un effetto nel browser, non da uno script inline
    // (uno script creato dal client non si esegue).
    assert!(!html.contains("<script"), "{html}");
}

#[test]
fn pagination_bar_uses_pagination_with_previous_next_and_current_page() {
    let html = ssr(|| {
        view! {
            <PaginationBar page=2 has_next=true href=Rc::new(|page| format!("?page={page}")) />
        }
        .to_html()
    });
    for expected in [
        "data-name=\"PaginationNav\"",
        "Pagina precedente",
        "Pagina successiva",
        "aria-current=\"page\"",
        "href=\"?page=1\"",
        "href=\"?page=3\"",
        "rel=\"external\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let current = from_marker(&html, "PaginationNav");
    let at = current.find("aria-current=\"page\"").unwrap();
    // La pagina corrente (indice 2) è la terza.
    assert!(
        current[at..].starts_with("aria-current=\"page\""),
        "{current}"
    );
    assert!(
        current[at..current[at..].find("</a>").unwrap() + at].contains(">3"),
        "{current}"
    );
}

fn grid_html(href: bool) -> String {
    ssr(move || {
        let rows = vec![row("100", "Reception", None), row("101", "Magazzino", None)];
        let direction = Signal::stored(SortDirection::Desc);
        let sort = GridSort {
            direction,
            href: Callback::new(|direction: SortDirection| match direction {
                SortDirection::Desc => "?ordine=numero-desc".to_string(),
                _ => "?ordine=numero".to_string(),
            }),
            select: None,
        };
        let columns = vec![
            GridColumn::new("number", "Numero", 120)
                .primary()
                .pinned()
                .sortable(sort),
            GridColumn::new("name", "Nome", 200).grow().hideable(),
        ];
        view! {
            <ListGrid
                label="Interni"
                columns=columns
                rows=Signal::stored(rows)
                row_key=Arc::new(|row: &ExtensionRow| row.number.clone())
                cell=Arc::new(|row: &ExtensionRow, column: &'static str| match column {
                    "number" => row.number.clone().into_any(),
                    _ => row.display_name.clone().into_any(),
                })
                row_href=Arc::new(move |row: &ExtensionRow| {
                    href.then(|| format!("/acme/admin/extensions/{}", row.number))
                })
                actions=Arc::new(|row: &ExtensionRow| {
                    let href = format!("/acme/admin/extensions/{}", row.number);
                    view! { <RowEditButton href=href /> }.into_any()
                })
                empty=|| view! { "Nessun interno corrisponde." }
            />
        }
        .to_html()
    })
}

#[test]
fn list_grid_uses_data_grid() {
    let html = grid_html(true);
    for expected in [
        "data-name=\"DataGrid\"",
        "data-name=\"GridHeaderCell\"",
        "data-name=\"GridCell\"",
        "data-key=\"100\"",
        "data-key=\"101\"",
        "Numero",
        "Nome",
        "Reception",
        // Ordinamento del server: link GET e `aria-sort` sull'intestazione.
        "aria-sort=\"descending\"",
        "href=\"?ordine=numero\"",
        "--col-number-size: 120",
        // Colonne nascondibili e fissabili (menu delle intestazioni).
        "data-name=\"DropdownMenu\"",
        "Colonne",
        "Fissa a sinistra",
        "Nascondi colonna",
        // Testo delle celle selezionabile.
        "select-text",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Nome accessibile italiano sulla griglia.
    let grid = from_marker(&html, "DataGrid");
    let tag = &grid[..grid.find('>').unwrap()];
    assert!(tag.contains("aria-label=\"Interni\""), "{tag}");
}

/// Le righe non hanno menu né script inline: quelle create dal client
/// (aggiornamenti, ricerca) non li eseguirebbero.
#[test]
fn list_grid_rows_have_no_menus_or_scripts() {
    let html = grid_html(true);
    let body = from_marker(&html, "GridBody");
    assert!(body.contains("data-name=\"RowEditButton\""), "{body}");
    assert!(!body.contains("<script"), "{body}");
    assert!(!body.contains("data-name=\"DropdownMenu\""), "{body}");
}

#[test]
fn list_grid_row_links_to_edit() {
    let html = grid_html(true);
    let link = "href=\"/acme/admin/extensions/100\" rel=\"external\"";
    // Cella principale (anche nella copia fissata a sinistra) e pulsante
    // "Modifica".
    assert!(html.matches(link).count() >= 3, "{html}");
    let edit = from_marker(&html, "RowEditButton");
    let edit = &edit[..edit.find("</a>").unwrap()];
    assert!(edit.contains(link), "{edit}");
    assert!(edit.contains("Modifica"), "{edit}");
    // Senza il permesso di lettura nessun collegamento sulla cella.
    let plain = grid_html(false);
    let cell_link = plain.matches(link).count();
    assert!(cell_link < html.matches(link).count(), "{plain}");
}

#[test]
fn list_grid_shows_the_empty_view_without_rows() {
    let html = ssr(|| {
        view! {
            <ListGrid
                label="Interni"
                columns=vec![GridColumn::new("number", "Numero", 120)]
                rows=Signal::stored(Vec::<ExtensionRow>::new())
                row_key=Arc::new(|row: &ExtensionRow| row.number.clone())
                cell=Arc::new(|row: &ExtensionRow, _: &'static str| row.number.clone().into_any())
                row_href=Arc::new(|_: &ExtensionRow| None)
                empty=|| view! { "Nessun interno corrisponde a «zzz»." }
            />
        }
        .to_html()
    });
    assert!(
        html.contains("Nessun interno corrisponde a «zzz»."),
        "{html}"
    );
}

#[test]
fn page_header_new_button() {
    let html = ssr(|| {
        view! {
            <PageHeader
                title="Interni"
                description="I telefoni del centralino."
                actions=Some(view! { <NewButton href="/acme/admin/extensions/new" label="Nuovo interno" /> }.into_any())
            />
        }
        .to_html()
    });
    for expected in [
        "text-xl",
        "I telefoni del centralino.",
        "text-sm text-muted-foreground",
        "href=\"/acme/admin/extensions/new\"",
        "rel=\"external\"",
        "Nuovo interno",
        "bg-primary",
        "data-name=\"NewButton\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

#[test]
fn edit_page_header_keeps_save_and_cancel_visible() {
    let html = ssr(|| {
        view! {
            <EditPageHeader
                title="Modifica interno 100"
                form="extension-form"
                cancel_href="/acme/admin/extensions"
                pending=Signal::stored(false)
                disabled=Signal::stored(false)
            />
        }
        .to_html()
    });
    for expected in [
        "Modifica interno 100",
        "form=\"extension-form\"",
        "type=\"submit\"",
        "Salva",
        "Annulla",
        "href=\"/acme/admin/extensions\"",
        "sticky",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
}

#[test]
fn kit_error_texts_are_unchanged() {
    // I testi degli errori passano invariati dai campi del kit.
    for message in [INVALID_CALLER_ID, DUPLICATE_EXTENSION, SERVICE_UNAVAILABLE] {
        let html = ssr(move || {
            let error = Signal::stored(Some(ManageError::at("number", message)));
            view! { <TextField name="number" label="Numero" required=true error=error /> }.to_html()
        });
        assert!(html.contains(message), "{message}: {html}");
    }
}

/// Il testo del toast viaggia come dato (attributo del trigger), mai come
/// codice: apostrofi e `</script>` arrivano letterali. sonner.js inserisce
/// il titolo come HTML, quindi il valore dell'attributo è già escapato.
#[test]
fn toast_text_is_data_and_escaped() {
    use yggdrasil_ui::pages::manage::{Toast, escape_html};
    assert_eq!(
        escape_html("O'Neil </script>"),
        "O&#39;Neil &lt;/script&gt;"
    );
    let html = ssr(|| view! { <Toast message="O'Neil </script>" /> }.to_html());
    assert!(
        html.contains("data-toast-title=\"O&amp;#39;Neil &amp;lt;/script&amp;gt;\""),
        "{html}"
    );
    assert!(!html.contains("</script>"), "{html}");
    assert!(!html.contains("<script"), "{html}");
}

/// Il toast si mostra senza codice costruito a runtime (niente
/// `Function::new_*`, cioè niente eval).
#[test]
fn toast_does_not_build_code_at_runtime() {
    let source = include_str!("../../src/pages/manage.rs");
    for forbidden in ["Function::new", "new_with_args", "new_no_args", "eval("] {
        assert!(!source.contains(forbidden), "{forbidden}");
    }
}

// --- Pagine di interni e code (Task 8) ----------------------------------------

use yggdrasil_ui::pages::extensions::ExtensionEditor;
use yggdrasil_ui::pages::manage::polled;
use yggdrasil_ui::pages::queues::{QueueEditor, QueueGrid, QueueNewForm};
use yggdrasil_ui::server::{
    AccessLevel, CallsAvailability, CurrentUser, ExtensionDetail, ExtensionUsage, MemberOption,
    Permissions, QueueDetail, QueueMember, QueueUsage,
};

/// Pagina `url` dentro la shell, come la serve il server dopo la guardia
/// (amministratore con `Scrittura` su tutto).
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

/// Componente renderizzato con i permessi `level` su tutto.
fn with_level(level: AccessLevel, render: impl FnOnce() -> AnyView + 'static) -> String {
    ssr(move || {
        provide_context(Permissions::all(level));
        render().to_html()
    })
}

/// Le pagine migrate non usano più i controlli nativi scritti a mano.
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

/// Intestazione di una pagina di modifica: titolo, Salva primario che invia
/// il modulo `form`, Annulla verso l'elenco.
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

fn extension_detail() -> ExtensionDetail {
    ExtensionDetail {
        user: None,
        encryption: "nessuna".to_string(),
        number: "100".to_string(),
        display_name: "Reception".to_string(),
        sip_username: "acme-100".to_string(),
        outbound_caller_id: Some("+390212345678".to_string()),
        registration: RegistrationState::Registered,
        active_calls: Some(1),
        calls: CallsAvailability::Known,
        sip_server: Some("pbx.example.it".to_string()),
        sip_port: 5060,
        devices: Default::default(),
        webrtc: false,
    }
}

fn extension_editor(level: AccessLevel) -> String {
    with_level(level, move || {
        let can_write = level >= AccessLevel::Scrittura;
        let status = polled(|| async {
            Ok::<Option<yggdrasil_ui::server::ExtensionStatus>, ManageError>(None)
        });
        view! {
            <ExtensionEditor
                detail=extension_detail()
                blockers=can_write.then(|| Ok(ExtensionUsage::default()))
                tenant="acme".to_string()
                can_write=can_write
                status=status
            />
        }
        .into_any()
    })
}

#[tokio::test]
async fn extension_edit_page_has_header_fields_credentials_and_delete() {
    let html = extension_editor(AccessLevel::Scrittura);
    assert_edit_header(
        &html,
        "Modifica interno 100",
        "extension-form",
        "/acme/admin/extensions",
    );
    for expected in [
        // Il nome dell'interno accanto al titolo.
        "Reception",
        "name=\"display_name\"",
        "value=\"Reception\"",
        "name=\"outbound_caller_id\"",
        "data-name=\"Field\"",
        // Campi brevi su due colonne sugli schermi larghi.
        "md:grid-cols-2",
        // Credenziali SIP in una Card con InputGroup e il pulsante Copia.
        "data-name=\"InputGroup\"",
        "value=\"acme-100\"",
        "data-copy-target=\"sip-username-current\"",
        "Non visualizzabile",
        "Rigenera password SIP",
        // Eliminazione in fondo, con il dialogo nell'HTML del server.
        "id=\"elimina\"",
        "Elimina interno",
        "data-name=\"AlertDialogBody\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Salva modifiche"), "{html}");
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn extension_page_is_read_only_without_write() {
    let html = extension_editor(AccessLevel::Lettura);
    assert!(html.contains(">Interno 100</h1>"), "{html}");
    for absent in [
        "data-name=\"EditPageHeader\"",
        "name=\"display_name\"",
        "Elimina interno",
        "Rigenera password SIP",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    assert!(html.contains("acme-100"), "{html}");
}

#[tokio::test]
async fn new_extension_page_has_the_edit_header_and_a_dense_form() {
    let html = page("/acme/admin/extensions/new");
    assert_edit_header(
        &html,
        "Nuovo interno",
        "extension-form",
        "/acme/admin/extensions",
    );
    // Breadcrumb con la voce figlia.
    assert!(
        html.contains("aria-current=\"page\" class=\"font-normal text-foreground\">Nuovo<"),
        "{html}"
    );
    for expected in [
        "name=\"number\"",
        "name=\"display_name\"",
        "name=\"outbound_caller_id\"",
        "md:grid-cols-2",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert!(!html.contains("Crea interno"), "{html}");
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn list_pages_have_a_description_and_a_primary_new_button() {
    for (url, title, new_label, new_href) in [
        (
            "/acme/admin/extensions",
            "Interni",
            "Nuovo interno",
            "/acme/admin/extensions/new",
        ),
        (
            "/acme/admin/queues",
            "Code",
            "Nuova coda",
            "/acme/admin/queues/new",
        ),
        (
            "/acme/admin/trunks",
            "Trunk",
            "Nuovo trunk",
            "/acme/admin/trunks/new",
        ),
    ] {
        let html = page(url);
        assert!(html.contains(&format!(">{title}</h1>")), "{url}: {html}");
        let new = from_marker(&html, "NewButton");
        let new = &new[..new.find("</a>").unwrap()];
        assert!(
            new.contains(&format!("href=\"{new_href}\"")),
            "{url}: {new}"
        );
        assert!(new.contains(new_label), "{url}: {new}");
        assert!(new.contains("bg-primary"), "{url}: {new}");
        // Descrizione compatta accanto al titolo, non un paragrafo a parte.
        let heading = &html[html.find(&format!(">{title}</h1>")).unwrap()..];
        assert!(
            heading[..200].contains("text-sm text-muted-foreground"),
            "{url}: {heading}"
        );
    }
}

fn queue_rows() -> Vec<QueueRow> {
    vec![QueueRow {
        number: "500".to_string(),
        display_name: "Assistenza".to_string(),
        strategy: Strategy::RingAll,
        members: vec!["100".to_string(), "101".to_string()],
    }]
}

#[tokio::test]
async fn queue_list_uses_list_grid_with_edit_buttons() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! {
            <QueueGrid
                rows=queue_rows()
                search=RwSignal::new(String::new())
                sort=RwSignal::new(Sort::from_query(None))
                tenant="acme".to_string()
                new_href="/acme/admin/queues/new".to_string()
                can_write=true
            />
        }
        .into_any()
    });
    for expected in [
        "data-name=\"ListGrid\"",
        "data-key=\"500\"",
        "Assistenza",
        "Squillano tutti",
        "2 interni: 100, 101",
        "href=\"/acme/admin/queues/500\" rel=\"external\"",
        "data-name=\"RowEditButton\"",
        "Cerca per numero, nome, strategia o membro",
        "1 coda",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let body = from_marker(&html, "GridBody");
    assert!(!body.contains("data-name=\"DropdownMenu\""), "{body}");
}

#[tokio::test]
async fn empty_queue_list_offers_the_first_queue() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! {
            <QueueGrid
                rows=Vec::new()
                search=RwSignal::new(String::new())
                sort=RwSignal::new(Sort::from_query(None))
                tenant="acme".to_string()
                new_href="/acme/admin/queues/new".to_string()
                can_write=true
            />
        }
        .into_any()
    });
    let empty = from_marker(&html, "Empty");
    assert!(empty.contains("Nessuna coda"), "{empty}");
    assert!(empty.contains("data-name=\"NewButton\""), "{empty}");
    assert!(empty.contains("Nuova coda"), "{empty}");
}

fn member_options() -> Vec<MemberOption> {
    ["100", "101"]
        .into_iter()
        .zip(["Reception", "Magazzino"])
        .map(|(number, name)| MemberOption {
            number: number.to_string(),
            display_name: name.to_string(),
        })
        .collect()
}

fn queue_editor(level: AccessLevel) -> String {
    with_level(level, move || {
        let can_write = level >= AccessLevel::Scrittura;
        let detail = QueueDetail {
            number: "500".to_string(),
            display_name: "Assistenza".to_string(),
            strategy: Strategy::LeastRecent,
            members: vec![QueueMember {
                number: "101".to_string(),
                display_name: Some("Magazzino".to_string()),
            }],
            names_visible: true,
        };
        view! {
            <QueueEditor
                detail=detail
                blockers=can_write.then(|| Ok(QueueUsage::default()))
                options=can_write.then(|| Ok(member_options()))
                tenant="acme".to_string()
            />
        }
        .into_any()
    })
}

#[tokio::test]
async fn queue_edit_page_uses_registry_controls() {
    let html = queue_editor(AccessLevel::Scrittura);
    assert_edit_header(
        &html,
        "Modifica coda 500",
        "queue-form",
        "/acme/admin/queues",
    );
    for expected in [
        "Assistenza",
        "data-name=\"Field\"",
        "md:grid-cols-2",
        // Strategia: SelectNative con il nome di sempre e la scelta salvata.
        "data-name=\"SelectNativeRoot\"",
        "name=\"strategy\"",
        "<option value=\"least_recent\" selected",
        "Confronta le strategie",
        "data-name=\"Collapsible\"",
        // Membri: Checkbox del registro, scelti come Badge.
        "data-name=\"MembersPicker\"",
        "data-name=\"Checkbox\"",
        "id=\"member-100\"",
        "id=\"member-101\"",
        "type=\"hidden\" name=\"members\" value=\"101\"",
        "data-name=\"Badge\"",
        "Cerca fra gli interni",
        "id=\"elimina\"",
        "Elimina coda",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    // Il membro scelto è spuntato, l'altro no.
    let chosen = from_marker(&html, "Checkbox");
    assert!(chosen.contains("id=\"member-100\""), "{chosen}");
    assert!(
        chosen[..chosen.find('>').unwrap()].contains("aria-checked=\"false\""),
        "{chosen}"
    );
    assert!(
        html.contains("aria-checked=\"true\" aria-label=\"101"),
        "{html}"
    );
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn queue_page_is_read_only_without_write() {
    let html = queue_editor(AccessLevel::Lettura);
    assert!(html.contains(">Coda 500</h1>"), "{html}");
    for absent in [
        "data-name=\"EditPageHeader\"",
        "name=\"members\"",
        "Elimina coda",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    assert!(html.contains("Magazzino"), "{html}");
}

#[tokio::test]
async fn new_queue_form_has_the_edit_header() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! { <QueueNewForm options=member_options() tenant="acme".to_string() /> }.into_any()
    });
    assert_edit_header(&html, "Nuova coda", "queue-form", "/acme/admin/queues");
    for expected in [
        "name=\"number\"",
        "<option value=\"ring_all\" selected",
        "data-name=\"MembersPicker\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert_no_native_controls(&html);
}

#[test]
fn copy_button_copies_the_value_of_an_input() {
    use yggdrasil_ui::pages::manage::COPY_SCRIPT;
    // Il campo delle credenziali è un <input readonly>: il testo è nel valore.
    assert!(COPY_SCRIPT.contains("t.value"), "{COPY_SCRIPT}");
}

#[test]
fn credentials_panel_uses_input_groups() {
    let html = yggdrasil_ui::render_ssr(|| {
        view! { <CredentialsPanel credentials=credentials() /> }.to_html()
    });
    assert!(
        html.matches("data-name=\"InputGroup\"").count() >= 3,
        "{html}"
    );
    assert!(html.contains("value=\"s3greta-sip\""), "{html}");
}

// --- Parcheggio, paging e filtro segretaria (Fase 2, pezzo 4, Task 12) ---

use yggdrasil_ui::call_apps::{
    filter_form_errors, lot_form_errors, page_form_errors, slot_range_label,
};

#[test]
fn lot_form_validates_ranges() {
    // I predefiniti del dominio passano.
    assert!(lot_form_errors(701, 10, 120).is_empty());
    assert!(lot_form_errors(1, 100, 10).is_empty());
    assert!(lot_form_errors(999_900, 100, 3600).is_empty());
    let fields = |errors: Vec<(&'static str, &'static str)>| {
        errors
            .into_iter()
            .map(|(field, _)| field)
            .collect::<Vec<_>>()
    };
    assert_eq!(fields(lot_form_errors(701, 0, 120)), ["slot_count"]);
    assert_eq!(fields(lot_form_errors(701, 101, 120)), ["slot_count"]);
    assert_eq!(fields(lot_form_errors(701, 10, 9)), ["timeout_s"]);
    assert_eq!(fields(lot_form_errors(701, 10, 3601)), ["timeout_s"]);
    assert_eq!(fields(lot_form_errors(0, 10, 120)), ["first_slot"]);
    assert_eq!(fields(lot_form_errors(999_999, 2, 120)), ["first_slot"]);
    assert_eq!(
        fields(lot_form_errors(0, 0, 0)),
        ["first_slot", "slot_count", "timeout_s"]
    );
    // Ogni messaggio è fra quelli che la UI mostra.
    for (_, message) in lot_form_errors(0, 0, 0)
        .into_iter()
        .chain(page_form_errors(0, 0))
        .chain(filter_form_errors(0, 0))
    {
        assert!(
            yggdrasil_ui::server::is_manage_message(message),
            "{message}"
        );
    }
    assert!(page_form_errors(1, 120).is_empty());
    assert_eq!(fields(page_form_errors(101, 120)), ["members"]);
    assert_eq!(fields(page_form_errors(2, 5)), ["max_seconds"]);
    assert!(filter_form_errors(1, 20).is_empty());
    assert_eq!(fields(filter_form_errors(0, 20)), ["secretaries"]);
    assert_eq!(fields(filter_form_errors(21, 20)), ["secretaries"]);
    assert_eq!(fields(filter_form_errors(1, 4)), ["ring_seconds"]);
    assert_eq!(slot_range_label(701, 10), "701-710");
    assert_eq!(slot_range_label(701, 1), "701");
}

#[test]
fn no_raw_controls_in_new_pages() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/pages");
    for file in [
        "parking.rs",
        "paging.rs",
        "secretary_filter.rs",
        "voicemail.rs",
        "conferences.rs",
        "voicemail_box.rs",
    ] {
        let path = root.join(file);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        for (index, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for raw in [
                "<select",
                "<table",
                "<button",
                "<textarea",
                "<details",
                "<audio",
                "NATIVE_SELECT_CLASS",
                "NATIVE_CHECKBOX_CLASS",
            ] {
                assert!(!line.contains(raw), "{file}:{}: {raw}: {line}", index + 1);
            }
            assert!(
                !line.contains("<input") || line.contains("type=\"hidden\""),
                "{file}:{}: {line}",
                index + 1
            );
        }
        // Le griglie e le intestazioni del registro.
        assert!(
            text.contains("ListGrid")
                || text.contains("CallAppGrid")
                || file == "secretary_filter.rs"
                || file == "voicemail_box.rs",
            "{file}"
        );
    }
}
