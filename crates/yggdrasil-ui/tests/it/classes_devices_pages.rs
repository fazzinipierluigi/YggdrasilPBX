//! Fase 2, pezzo 1 (Task 5): pagine delle classi di servizio e sezione
//! "Dispositivi e reperibilità" della pagina dell'interno, renderizzate dal
//! server con i componenti del registro rust-ui.

use leptos::prelude::*;
use yggdrasil_ui::layout::{NavIcon, tenant_nav, tenant_nav_groups};
use yggdrasil_ui::pages::classes::{ClassEditor, ClassGrid, ClassNewForm};
use yggdrasil_ui::pages::extensions::{ExtensionEditor, mobile_warning};
use yggdrasil_ui::pages::manage::{Sort, polled};
use yggdrasil_ui::server::{
    AccessLevel, CallsAvailability, ClassDetail, ClassInfo, ExtensionChoices, ExtensionDetail,
    ExtensionDevices, ExtensionUsage, ManageError, MemberOption, Permissions, RegistrationState,
    RouteOption,
};

fn ssr(render: impl FnOnce() -> String + 'static) -> String {
    let _ = any_spawner::Executor::init_tokio();
    yggdrasil_ui::render_ssr(render)
}

/// Componente renderizzato con i permessi `level` su tutto.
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

/// Nessun controllo nativo scritto a mano.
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

/// Intestazione di una pagina di modifica: titolo, Salva che invia `form`,
/// Annulla verso l'elenco.
fn assert_edit_header(html: &str, title: &str, form: &str, list: &str) {
    let header = from_marker(html, "EditPageHeader");
    assert!(
        header.contains(&format!(">{title}</h1>")),
        "{title}: {header}"
    );
    assert!(header.contains(&format!("form=\"{form}\"")), "{header}");
    assert!(header.contains(">Salva<"), "{header}");
    assert!(header.contains(&format!("href=\"{list}\"")), "{header}");
    assert!(
        html.contains(&format!("id=\"{form}\"")),
        "modulo {form}: {html}"
    );
}

// --- Navigazione ---------------------------------------------------------------

/// "Classi di servizio" sta nel gruppo Telefonia e richiede `Routes: Elenco`;
/// `tenant_nav` resta piatta.
#[test]
fn class_entry_needs_routes_elenco() {
    let with_routes = Permissions {
        routes: AccessLevel::Elenco,
        ..Permissions::default()
    };
    let nav = tenant_nav_groups("acme", &with_routes);
    assert_eq!(nav.len(), 2);
    assert_eq!(nav[0].label, "Telefonia");
    assert_eq!(nav[1].label, "Personale");
    let classes = nav[0]
        .items
        .iter()
        .find(|item| item.label == "Classi di servizio")
        .expect("voce Classi di servizio");
    assert_eq!(classes.href, "/acme/admin/classes");
    assert_eq!(classes.icon, NavIcon::Classes);
    assert!(
        tenant_nav("acme", &with_routes)
            .iter()
            .any(|item| item.href == "/acme/admin/classes")
    );
    let without = Permissions {
        extensions: AccessLevel::Scrittura,
        ..Permissions::default()
    };
    assert!(
        !tenant_nav("acme", &without)
            .iter()
            .any(|item| item.label == "Classi di servizio")
    );
}

// --- Classi di servizio ----------------------------------------------------------

fn class_rows() -> Vec<ClassInfo> {
    vec![ClassInfo {
        name: "italia".to_string(),
        description: Some("Solo Italia".to_string()),
        allowed_routes: vec!["nazionali".to_string(), "cellulari".to_string()],
    }]
}

fn class_grid(rows: Vec<ClassInfo>, level: AccessLevel) -> String {
    with_level(level, move || {
        let can_write = level >= AccessLevel::Scrittura;
        view! {
            <ClassGrid
                rows=rows
                search=RwSignal::new(String::new())
                sort=RwSignal::new(Sort::from_query(None))
                tenant="acme".to_string()
                new_href="/acme/admin/classes/new".to_string()
                can_write=can_write
            />
        }
        .into_any()
    })
}

#[tokio::test]
async fn class_list_uses_list_grid_with_edit_buttons() {
    let html = class_grid(class_rows(), AccessLevel::Scrittura);
    for expected in [
        "data-name=\"ListGrid\"",
        "data-key=\"italia\"",
        "Solo Italia",
        "2 rotte: nazionali, cellulari",
        "href=\"/acme/admin/classes/italia\" rel=\"external\"",
        "data-name=\"RowEditButton\"",
        "1 classe",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    let body = from_marker(&html, "GridBody");
    assert!(!body.contains("data-name=\"DropdownMenu\""), "{body}");
    // Una classe senza rotte permette solo le chiamate interne.
    let html = class_grid(
        vec![ClassInfo {
            name: "interne".to_string(),
            description: None,
            allowed_routes: Vec::new(),
        }],
        AccessLevel::Elenco,
    );
    assert!(
        html.contains("Nessuna rotta: solo chiamate interne"),
        "{html}"
    );
}

#[tokio::test]
async fn empty_class_list_offers_the_first_class() {
    let html = class_grid(Vec::new(), AccessLevel::Scrittura);
    let empty = from_marker(&html, "Empty");
    assert!(empty.contains("Nessuna classe di servizio"), "{empty}");
    assert!(empty.contains("data-name=\"NewButton\""), "{empty}");
    assert!(empty.contains("Nuova classe"), "{empty}");
    let html = class_grid(Vec::new(), AccessLevel::Elenco);
    assert!(!html.contains("data-name=\"NewButton\""), "{html}");
}

fn route_options() -> Vec<RouteOption> {
    [("nazionali", "_0X."), ("internazionali", "_00X.")]
        .into_iter()
        .map(|(name, pattern)| RouteOption {
            name: name.to_string(),
            pattern: pattern.to_string(),
        })
        .collect()
}

fn class_editor(level: AccessLevel) -> String {
    with_level(level, move || {
        let detail = ClassDetail {
            name: "italia".to_string(),
            description: Some("Solo Italia".to_string()),
            allowed_routes: vec!["nazionali".to_string()],
            extensions: vec!["100".to_string()],
            hidden_extensions: 0,
        };
        let options = (level >= AccessLevel::Scrittura).then(|| Ok(route_options()));
        view! { <ClassEditor detail=detail options=options tenant="acme".to_string() /> }.into_any()
    })
}

#[tokio::test]
async fn class_edit_page_picks_routes_with_registry_checkboxes() {
    let html = class_editor(AccessLevel::Scrittura);
    assert_edit_header(
        &html,
        "Modifica classe italia",
        "class-form",
        "/acme/admin/classes",
    );
    for expected in [
        "Solo Italia",
        "data-name=\"Field\"",
        "name=\"description\"",
        "type=\"hidden\" name=\"name\" value=\"italia\"",
        "data-name=\"RoutesPicker\"",
        "data-name=\"Checkbox\"",
        "id=\"route-nazionali\"",
        "id=\"route-internazionali\"",
        "_00X.",
        // Le rotte scelte viaggiano nel campo nascosto `allowed_routes`.
        "type=\"hidden\" name=\"allowed_routes\" value=\"nazionali\"",
        "aria-checked=\"true\" aria-label=\"nazionali",
        "aria-checked=\"false\" aria-label=\"internazionali",
        // Gli interni che la usano, e l'eliminazione in fondo.
        "data-name=\"ClassExtensions\"",
        "href=\"/acme/admin/extensions/100\"",
        "id=\"elimina\"",
        "Elimina classe",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn class_page_is_read_only_without_write() {
    let html = class_editor(AccessLevel::Elenco);
    assert!(html.contains(">Classe italia</h1>"), "{html}");
    for absent in [
        "data-name=\"EditPageHeader\"",
        "name=\"allowed_routes\"",
        "Elimina classe",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
    assert!(html.contains("nazionali"), "{html}");
    // Con `Elenco` sugli interni il numero si vede ma non è un collegamento.
    assert!(html.contains("100"), "{html}");
    assert!(
        !html.contains("href=\"/acme/admin/extensions/100\""),
        "{html}"
    );
}

#[tokio::test]
async fn new_class_form_has_the_edit_header() {
    let html = with_level(AccessLevel::Scrittura, || {
        view! { <ClassNewForm options=route_options() tenant="acme".to_string() /> }.into_any()
    });
    assert_edit_header(&html, "Nuova classe", "class-form", "/acme/admin/classes");
    for expected in [
        "name=\"name\"",
        "name=\"description\"",
        "data-name=\"RoutesPicker\"",
        "type=\"hidden\" name=\"allowed_routes\" value=\"\"",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    assert_no_native_controls(&html);
}

// --- Dispositivi e reperibilità ------------------------------------------------------

fn detail(number: &str, devices: ExtensionDevices) -> ExtensionDetail {
    ExtensionDetail {
        user: None,
        encryption: "nessuna".to_string(),
        number: number.to_string(),
        display_name: "Reception".to_string(),
        sip_username: format!("acme-{number}"),
        outbound_caller_id: None,
        registration: RegistrationState::Registered,
        active_calls: None,
        calls: CallsAvailability::Hidden,
        sip_server: Some("pbx.example.it".to_string()),
        sip_port: 5060,
        devices,
        webrtc: false,
    }
}

fn form_options() -> ExtensionChoices {
    ExtensionChoices {
        tls_available: false,
        classes: vec!["interne".to_string(), "italia".to_string()],
        desk_users: vec![
            MemberOption {
                number: "100".to_string(),
                display_name: "Mario Rossi".to_string(),
            },
            MemberOption {
                number: "101".to_string(),
                display_name: "Magazzino".to_string(),
            },
        ],
    }
}

fn editor(level: AccessLevel, detail: ExtensionDetail) -> String {
    with_level(level, move || {
        let can_write = level >= AccessLevel::Scrittura;
        let status = polled(|| async {
            Ok::<Option<yggdrasil_ui::server::ExtensionStatus>, ManageError>(None)
        });
        view! {
            <ExtensionEditor
                detail=detail
                blockers=can_write.then(|| Ok(ExtensionUsage::default()))
                tenant="acme".to_string()
                can_write=can_write
                status=status
                form_options=can_write.then(|| Ok(form_options()))
            />
        }
        .into_any()
    })
}

fn person() -> ExtensionDevices {
    ExtensionDevices {
        class_of_service: Some("interne".to_string()),
        max_devices: 2,
        mobile_number: Some("0331234567".to_string()),
        mobile_delay: Some(15),
        mobile_unreachable: true,
        has_pin: true,
        located_at: Some("200".to_string()),
        ..ExtensionDevices::default()
    }
}

#[tokio::test]
async fn extension_page_has_the_devices_section_in_the_same_form() {
    let html = editor(AccessLevel::Scrittura, detail("100", person()));
    let form = from_marker(&html, "DevicesCard");
    for expected in [
        "Dispositivi e reperibilità",
        "name=\"class_of_service\"",
        "<option value=\"\"",
        "Nessuna: tutte le rotte",
        "<option value=\"interne\" selected",
        "<option value=\"italia\"",
        "name=\"max_devices\"",
        "<option value=\"2\" selected",
        "name=\"mobile_number\"",
        "value=\"0331234567\"",
        "type=\"hidden\" name=\"mobile_mode\" value=\"together\"",
        "type=\"hidden\" name=\"mobile_delay\" value=\"\"",
        "type=\"hidden\" name=\"hot_desk\" value=\"false\"",
        // Review Focus 2: il cellulare non è raggiungibile con la classe.
        "data-name=\"MobileWarning\"",
    ] {
        assert!(form.contains(expected), "{expected}: {form}");
    }
    // Un solo modulo, salvato dal pulsante dell'intestazione.
    assert!(html.contains("action=\"/api/extension_save\""), "{html}");
    assert_eq!(html.matches("id=\"extension-form\"").count(), 1, "{html}");
    // PIN: si imposta o si toglie, il campo è vuoto e il valore non c'è.
    let pin = from_marker(&html, "PinCard");
    for expected in [
        "PIN impostato",
        "name=\"pin\"",
        "type=\"password\"",
        "Cambia PIN",
        "Togli PIN",
        "Nella postazione",
        "href=\"/acme/admin/extensions/200\"",
    ] {
        assert!(pin.contains(expected), "{expected}: {pin}");
    }
    let field = &pin[pin.find("name=\"pin\"").unwrap()..];
    let field = &field[..field.find('>').unwrap()];
    assert!(
        !field.contains("value=\"") || field.contains("value=\"\""),
        "{field}"
    );
    assert_no_native_controls(&html);
}

#[tokio::test]
async fn reachable_mobile_has_no_warning_and_no_pin_offers_to_set_it() {
    let devices = ExtensionDevices {
        mobile_number: Some("0331234567".to_string()),
        ..ExtensionDevices::default()
    };
    let html = editor(AccessLevel::Scrittura, detail("100", devices));
    assert!(!html.contains("data-name=\"MobileWarning\""), "{html}");
    assert!(
        html.contains("type=\"hidden\" name=\"mobile_mode\" value=\"together\""),
        "{html}"
    );
    let pin = from_marker(&html, "PinCard");
    assert!(pin.contains("Nessun PIN"), "{pin}");
    assert!(pin.contains("Imposta PIN"), "{pin}");
    assert!(!pin.contains("Togli PIN"), "{pin}");
}

#[tokio::test]
async fn devices_are_read_only_without_write() {
    let html = editor(AccessLevel::Lettura, detail("100", person()));
    for expected in [
        "Dispositivi e reperibilità",
        "interne",
        "0331234567",
        "dopo 15 secondi",
        "data-name=\"MobileWarning\"",
        "PIN impostato",
        "Nella postazione",
    ] {
        assert!(html.contains(expected), "{expected}: {html}");
    }
    for absent in [
        "name=\"class_of_service\"",
        "name=\"pin\"",
        "Togli PIN",
        "Fai entrare",
    ] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
}

fn desk(occupant: Option<(&str, &str)>) -> ExtensionDetail {
    detail(
        "200",
        ExtensionDevices {
            hot_desk: true,
            occupant: occupant.map(|(number, _)| number.to_string()),
            occupant_name: occupant.map(|(_, name)| name.to_string()),
            ..ExtensionDevices::default()
        },
    )
}

#[tokio::test]
async fn occupied_desk_shows_the_occupant_and_the_commands() {
    let html = editor(AccessLevel::Scrittura, desk(Some(("100", "Mario Rossi"))));
    let card = from_marker(&html, "DeskCard");
    for expected in [
        "Postazione condivisa",
        "Occupata da",
        "100",
        "Mario Rossi",
        "Fai entrare",
        "name=\"user\"",
        "<option value=\"101\"",
        "Libera postazione",
    ] {
        assert!(card.contains(expected), "{expected}: {card}");
    }
    // Una postazione non ha PIN.
    assert!(!html.contains("data-name=\"PinCard\""), "{html}");
    assert!(
        html.contains("type=\"hidden\" name=\"hot_desk\" value=\"true\""),
        "{html}"
    );
    assert_no_native_controls(&html);

    let html = editor(AccessLevel::Lettura, desk(Some(("100", "Mario Rossi"))));
    let card = from_marker(&html, "DeskCard");
    assert!(card.contains("Occupata da"), "{card}");
    assert!(card.contains("Mario Rossi"), "{card}");
    for absent in ["Fai entrare", "Libera postazione", "name=\"user\""] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
}

#[tokio::test]
async fn free_desk_offers_only_to_let_someone_in() {
    let html = editor(AccessLevel::Scrittura, desk(None));
    let card = from_marker(&html, "DeskCard");
    assert!(card.contains("Libera"), "{card}");
    assert!(card.contains("Fai entrare"), "{card}");
    assert!(!card.contains("Libera postazione"), "{card}");
}

// --- Giro di correzioni ------------------------------------------------------

/// Tag di apertura dell'elemento con `data-name="{name}"`.
fn opening_tag<'a>(html: &'a str, name: &str) -> &'a str {
    let element = from_marker(html, name);
    &element[..element.find('>').unwrap()]
}

/// Una postazione non sceglie telefoni né cellulare: viaggiano solo i
/// valori fissi. I campi del telefono restano montati (nascosti e
/// disattivati, quindi non inviati): quello che si scrive non si perde se
/// si cambia idea.
#[tokio::test]
async fn desk_sends_only_the_fixed_devices() {
    let html = editor(AccessLevel::Scrittura, desk(None));
    let fixed = opening_tag(&html, "DeskDevices");
    assert!(!fixed.contains("disabled"), "{fixed}");
    let card = from_marker(&html, "DeskDevices");
    for expected in [
        "type=\"hidden\" name=\"max_devices\" value=\"1\"",
        "type=\"hidden\" name=\"mobile_number\" value=\"\"",
        "type=\"hidden\" name=\"mobile_mode\" value=\"together\"",
        "type=\"hidden\" name=\"mobile_delay\" value=\"\"",
        "Una postazione ha un solo telefono e nessun cellulare.",
    ] {
        assert!(card.contains(expected), "{expected}: {card}");
    }
    let phones = opening_tag(&html, "PhoneDevices");
    assert!(phones.contains("disabled"), "{phones}");
    assert!(phones.contains("hidden"), "{phones}");
    // Per un interno qualunque è il contrario.
    let html = editor(AccessLevel::Scrittura, detail("100", person()));
    assert!(
        opening_tag(&html, "DeskDevices").contains("disabled"),
        "{html}"
    );
    let phones = opening_tag(&html, "PhoneDevices");
    assert!(!phones.contains("disabled"), "{phones}");
    assert!(html.contains("value=\"0331234567\""), "{html}");
}

/// L'esempio del cellulare sta nel suggerimento, non nel campo; il ritardo
/// vale solo con «Dopo un ritardo» ed è obbligatorio.
#[tokio::test]
async fn mobile_example_is_a_hint_and_rings_only_together() {
    let html = editor(AccessLevel::Scrittura, detail("100", person()));
    assert!(!html.contains("placeholder=\"0331234567\""), "{html}");
    assert!(html.contains("per esempio 0331234567"), "{html}");
    assert!(!html.contains("Dopo un ritardo"), "{html}");
    assert!(!html.contains("data-name=\"MobileDelay\""), "{html}");
    assert!(
        html.contains("type=\"hidden\" name=\"mobile_delay\" value=\"\""),
        "{html}"
    );
}

/// Un interno appena diventato postazione (stato riletto dopo il
/// salvataggio, elenco del modulo letto prima) non si propone per entrare
/// in sé stesso.
#[tokio::test]
async fn desk_is_not_offered_to_itself() {
    let html = with_level(AccessLevel::Scrittura, || {
        let status = polled(|| async {
            Ok::<Option<yggdrasil_ui::server::ExtensionStatus>, ManageError>(None)
        });
        status
            .last_valid
            .set(Some(Some(yggdrasil_ui::server::ExtensionStatus::from(
                detail(
                    "100",
                    ExtensionDevices {
                        hot_desk: true,
                        ..ExtensionDevices::default()
                    },
                ),
            ))));
        view! {
            <ExtensionEditor
                detail=detail("100", ExtensionDevices::default())
                blockers=Some(Ok(ExtensionUsage::default()))
                tenant="acme".to_string()
                can_write=true
                status=status
                form_options=Some(Ok(form_options()))
            />
        }
        .into_any()
    });
    let card = from_marker(&html, "DeskCard");
    assert!(!card.contains("<option value=\"100\""), "{card}");
    assert!(card.contains("<option value=\"101\""), "{card}");
}

/// La colonna di destra segue lo stato riletto dal server, non quello
/// della pagina: dopo un salvataggio che rende l'interno una postazione la
/// scheda del PIN diventa quella della postazione, senza ricaricare.
#[tokio::test]
async fn side_column_follows_the_saved_state() {
    let html = with_level(AccessLevel::Scrittura, || {
        let status = polled(|| async {
            Ok::<Option<yggdrasil_ui::server::ExtensionStatus>, ManageError>(None)
        });
        status
            .last_valid
            .set(Some(Some(yggdrasil_ui::server::ExtensionStatus::from(
                desk(None),
            ))));
        let initial = detail("200", ExtensionDevices::default());
        view! {
            <ExtensionEditor
                detail=initial
                blockers=Some(Ok(ExtensionUsage::default()))
                tenant="acme".to_string()
                can_write=true
                status=status
                form_options=Some(Ok(form_options()))
            />
        }
        .into_any()
    });
    assert!(html.contains("data-name=\"DeskCard\""), "{html}");
    assert!(!html.contains("data-name=\"PinCard\""), "{html}");
}

#[test]
fn mobile_warning_names_the_cause() {
    let base = ExtensionDevices {
        mobile_number: Some("101".to_string()),
        mobile_unreachable: true,
        ..ExtensionDevices::default()
    };
    let internal = mobile_warning(&ExtensionDevices {
        mobile_internal: true,
        ..base.clone()
    })
    .unwrap();
    assert!(
        internal.contains("numero di un interno, di una coda"),
        "{internal}"
    );
    assert!(!internal.contains("aggiungi una rotta"), "{internal}");
    let with_class = mobile_warning(&ExtensionDevices {
        class_of_service: Some("italia".to_string()),
        ..base.clone()
    })
    .unwrap();
    assert!(with_class.contains("classe italia"), "{with_class}");
    assert!(
        with_class.contains("aggiungi una rotta alla classe"),
        "{with_class}"
    );
    let without_class = mobile_warning(&base).unwrap();
    assert!(
        !without_class.contains("aggiungi una rotta"),
        "{without_class}"
    );
    assert!(
        mobile_warning(&ExtensionDevices {
            mobile_unreachable: false,
            ..base
        })
        .is_none()
    );
}

// --- Telefono nel browser (Fase 4, pezzo 12a, spec 12 §8.4) -------------------

/// Il primo tag `<{tag}` dopo `data-name="{name}"`, senza il valore di
/// `class` (le classi `disabled:` di Tailwind non sono l'attributo).
fn tag_after(html: &str, name: &str, tag: &str) -> String {
    let from = from_marker(html, name);
    let at = from
        .find(&format!("<{tag}"))
        .unwrap_or_else(|| panic!("{tag}: {from}"));
    let tag = &from[at..at + from[at..].find('>').unwrap()];
    match tag.find(" class=\"") {
        Some(start) => {
            let value = start + " class=\"".len();
            let end = value + tag[value..].find('"').unwrap();
            format!("{}{}", &tag[..start], &tag[end + 1..])
        }
        None => tag.to_string(),
    }
}

#[tokio::test]
async fn extension_switch_ssr() {
    use yggdrasil_ui::pages::extensions::{WEBRTC_DESCRIPTION, WEBRTC_LABEL};
    use yggdrasil_ui::server::INVALID_WEBRTC;
    // Interno di sole cifre, acceso: lo `Switch` si usa e il valore viaggia.
    let on = ExtensionDetail {
        webrtc: true,
        ..detail("166", ExtensionDevices::default())
    };
    let html = editor(AccessLevel::Scrittura, on);
    let field = from_marker(&html, "WebRtcField");
    assert!(field.contains(WEBRTC_LABEL), "{field}");
    assert!(field.contains(WEBRTC_DESCRIPTION), "{field}");
    let switch = tag_after(&html, "WebRtcField", "button");
    assert!(switch.contains("data-name=\"Switch\""), "{switch}");
    assert!(switch.contains("id=\"field-webrtc\""), "{switch}");
    assert!(switch.contains("aria-checked=\"true\""), "{switch}");
    assert!(!switch.contains("disabled"), "{switch}");
    assert!(
        field.contains("type=\"hidden\" name=\"webrtc\" value=\"true\""),
        "{field}"
    );
    assert!(!html.contains("data-name=\"WebRtcNotAllowed\""), "{html}");
    assert_no_native_controls(&html);

    // Postazione e numero con lettere: disattivato con il `Tooltip`, e il
    // campo non viaggia (resta com'è).
    for detail in [desk(None), detail("2a", ExtensionDevices::default())] {
        let html = editor(AccessLevel::Scrittura, detail);
        let switch = tag_after(&html, "WebRtcField", "button");
        assert!(switch.contains("data-name=\"Switch\""), "{switch}");
        assert!(switch.contains("disabled"), "{switch}");
        let tooltip = from_marker(&html, "WebRtcNotAllowed");
        assert!(tooltip.contains("data-name=\"Switch\""), "{tooltip}");
        assert!(tooltip.contains(INVALID_WEBRTC), "{tooltip}");
        assert!(!html.contains("name=\"webrtc\""), "{html}");
        assert_no_native_controls(&html);
    }
}
