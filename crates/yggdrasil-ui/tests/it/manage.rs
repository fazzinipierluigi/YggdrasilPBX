//! Fondamenta delle pagine di gestione: navigazione filtrata per permesso
//! (sidebar e Sheet su schermi stretti), pagine dichiarate con il loro titolo,
//! errori dei moduli solo dall'elenco chiuso.

use leptos::prelude::*;
use yggdrasil_ui::layout::{
    NavGroup, NavIcon, NavItem, mark_active, platform_nav, tenant_nav, tenant_nav_groups,
};
use yggdrasil_ui::server::{AccessLevel, CurrentUser, ManageError, Permissions};

fn pending_status_backend() -> yggdrasil_ui::server::StatusBackend {
    yggdrasil_ui::server::StatusBackend {
        tenant_system_status: |_| Box::pin(std::future::pending()),
        platform_system_status: || Box::pin(std::future::pending()),
    }
}

/// Pagina `url` renderizzata come la serve il server dopo la guardia:
/// utente corrente e, per le pagine del tenant, i suoi permessi nel contesto.
fn render(url: &str, permissions: Option<Permissions>) -> String {
    let _ = any_spawner::Executor::init_tokio();
    let options = leptos::config::LeptosOptions::builder()
        .output_name("yggdrasil")
        .build();
    let url = url.to_string();
    yggdrasil_ui::render_ssr(move || {
        provide_context(pending_status_backend());
        provide_context(leptos_router::location::RequestUrl::new(&url));
        provide_context(CurrentUser {
            name: "mrossi".to_string(),
        });
        if let Some(permissions) = permissions {
            provide_context(permissions);
        }
        yggdrasil_ui::shell(options).to_html()
    })
}

fn admin() -> Permissions {
    Permissions::all(AccessLevel::Scrittura)
}

/// Inizio dello Sheet per schermi stretti: le voci prima sono della
/// sidebar, quelle dopo dello Sheet (lo stesso contenuto).
fn sheet_start(html: &str) -> usize {
    html.find("data-name=\"SheetContent\"")
        .unwrap_or(html.len())
}

/// Le voci della sidebar (`data-name="SidenavLink"`), con `href` e testo.
fn sidebar_links(html: &str) -> Vec<(String, String)> {
    links_after(&html[..sheet_start(html)], "data-name=\"SidenavLink\"")
}

/// Le voci dello Sheet per schermi stretti.
fn mobile_links(html: &str) -> Vec<(String, String)> {
    links_after(&html[sheet_start(html)..], "data-name=\"SidenavLink\"")
}

fn links_after(html: &str, marker: &str) -> Vec<(String, String)> {
    let mut links = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find(marker) {
        // Inizio del tag `<a` che contiene il marcatore.
        let tag_start = rest[..start].rfind("<a").expect("<a");
        let tag = &rest[tag_start..];
        let href_start = tag.find("href=\"").expect("href") + 6;
        let href_end = href_start + tag[href_start..].find('"').unwrap();
        let text_start = tag.find('>').unwrap() + 1;
        let text_end = tag.find("</a>").unwrap();
        // Il testo della voce, senza il `<title>` dell'icona SVG.
        let inner = &tag[text_start..text_end];
        let inner = match inner.find("</svg>") {
            Some(end) => &inner[end..],
            None => inner,
        };
        let text = strip_tags(inner);
        links.push((tag[href_start..href_end].to_string(), text));
        rest = &rest[start + marker.len()..];
    }
    links
}

fn strip_tags(fragment: &str) -> String {
    let mut text = String::new();
    let mut inside = false;
    for c in fragment.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => text.push(c),
            _ => {}
        }
    }
    text.trim().to_string()
}

fn owned(links: &[(&str, &str)]) -> Vec<(String, String)> {
    links
        .iter()
        .map(|(href, text)| (href.to_string(), text.to_string()))
        .collect()
}

/// Voci nell'ordine dei gruppi: Panoramica, Telefonia, Sistema, Automazioni,
/// Utenti e ruoli, Personale.
const ADMIN_NAV: &[(&str, &str)] = &[
    ("/acme/", "Dashboard"),
    ("/acme/admin/calls", "Chiamate attive"),
    ("/acme/admin/cdr", "Registro chiamate"),
    ("/acme/admin/recordings", "Registrazioni"),
    ("/acme/admin/extensions", "Interni"),
    ("/acme/admin/phones", "Telefoni"),
    ("/acme/admin/contacts", "Rubrica"),
    ("/acme/admin/queues", "Code"),
    ("/acme/admin/sounds", "Audio"),
    ("/acme/admin/ivrs", "IVR"),
    ("/acme/admin/ring-groups", "Ring group"),
    ("/acme/admin/parking", "Parcheggio"),
    ("/acme/admin/paging", "Paging"),
    ("/acme/admin/voicemail", "Caselle vocali"),
    ("/acme/admin/conferences", "Conferenze"),
    ("/acme/admin/trunks", "Trunk"),
    ("/acme/admin/outbound-routes", "Rotte in uscita"),
    ("/acme/admin/inbound-routes", "Rotte in entrata"),
    ("/acme/admin/schedules", "Orari"),
    ("/acme/admin/classes", "Classi di servizio"),
    ("/acme/admin/settings", "Impostazioni"),
    ("/acme/admin/vault", "Credenziali"),
    ("/acme/admin/actuators", "Attuatori"),
    ("/acme/admin/dynamic-routes", "Instradamenti dinamici"),
    ("/acme/admin/scripts", "Script"),
    ("/acme/admin/users", "Utenti"),
    ("/acme/admin/roles", "Ruoli"),
    ("/acme/admin/personal-tokens", "Token personali"),
    ("/acme/admin/applications", "Applicazioni"),
    ("/acme/admin/me/phone", "Il mio telefono"),
    ("/acme/admin/me/contacts", "I miei contatti"),
    ("/acme/admin/me/tokens", "I miei token"),
];

#[tokio::test]
async fn admin_sees_every_tenant_entry_in_sidebar_and_mobile_sheet() {
    let html = render("/acme/admin/extensions", Some(admin()));
    assert_eq!(sidebar_links(&html), owned(ADMIN_NAV), "{html}");
    assert_eq!(mobile_links(&html), owned(ADMIN_NAV), "{html}");
    // Navigazione completa (`rel="external"`): ogni pagina passa dalla
    // guardia del server.
    assert!(
        html.matches("rel=\"external\"").count() >= 2 * ADMIN_NAV.len(),
        "{html}"
    );
}

#[tokio::test]
async fn entries_are_filtered_by_the_permissions_of_the_user() {
    let permissions = Permissions {
        extensions: AccessLevel::Elenco,
        queues: AccessLevel::Scrittura,
        ..Permissions::default()
    };
    let html = render("/acme/admin/queues", Some(permissions));
    let expected = owned(&[
        ("/acme/admin/extensions", "Interni"),
        ("/acme/admin/queues", "Code"),
        ("/acme/admin/me/contacts", "I miei contatti"),
        ("/acme/admin/me/tokens", "I miei token"),
    ]);
    assert_eq!(sidebar_links(&html), expected, "{html}");
    assert_eq!(mobile_links(&html), expected, "{html}");
    for absent in ["Dashboard", "Trunk", "Rotte in uscita", "Chiamate attive"] {
        assert!(!html.contains(&format!(">{absent}<")), "{absent}: {html}");
    }
}

/// La dashboard richiede `Stato: Lettura`: con `Stato: Elenco` la voce non
/// compare (porterebbe a una pagina 403).
#[test]
fn dashboard_entry_requires_stato_lettura() {
    let elenco = Permissions {
        stato: AccessLevel::Elenco,
        ..Permissions::default()
    };
    assert!(tenant_nav("acme", &elenco).is_empty());
    let lettura = Permissions {
        stato: AccessLevel::Lettura,
        ..Permissions::default()
    };
    assert_eq!(
        tenant_nav_groups("acme", &lettura),
        vec![
            NavGroup {
                label: "Panoramica",
                items: vec![NavItem {
                    href: "/acme/".to_string(),
                    label: "Dashboard",
                    icon: NavIcon::Dashboard,
                    active: false,
                }],
            },
            NavGroup {
                label: "Personale",
                items: vec![
                    NavItem {
                        href: "/acme/admin/me/contacts".to_string(),
                        label: "I miei contatti",
                        icon: NavIcon::PersonalContacts,
                        active: false,
                    },
                    NavItem {
                        href: "/acme/admin/me/tokens".to_string(),
                        label: "I miei token",
                        icon: NavIcon::MyTokens,
                        active: false,
                    },
                ],
            },
        ]
    );
}

/// `tenant_nav` resta piatta, nell'ordine di sempre (la consuma la TUI); i
/// gruppi della sidebar web sono `tenant_nav_groups`.
#[test]
fn flat_tenant_nav_keeps_its_order() {
    let flat: Vec<(String, &str)> = tenant_nav("acme", &admin())
        .into_iter()
        .map(|item| (item.href, item.label))
        .collect();
    let expected: Vec<(String, &str)> = [
        ("/acme/", "Dashboard"),
        ("/acme/admin/extensions", "Interni"),
        ("/acme/admin/phones", "Telefoni"),
        ("/acme/admin/contacts", "Rubrica"),
        ("/acme/admin/queues", "Code"),
        ("/acme/admin/sounds", "Audio"),
        ("/acme/admin/ivrs", "IVR"),
        ("/acme/admin/ring-groups", "Ring group"),
        ("/acme/admin/parking", "Parcheggio"),
        ("/acme/admin/paging", "Paging"),
        ("/acme/admin/voicemail", "Caselle vocali"),
        ("/acme/admin/conferences", "Conferenze"),
        ("/acme/admin/trunks", "Trunk"),
        ("/acme/admin/outbound-routes", "Rotte in uscita"),
        ("/acme/admin/inbound-routes", "Rotte in entrata"),
        ("/acme/admin/schedules", "Orari"),
        ("/acme/admin/classes", "Classi di servizio"),
        ("/acme/admin/calls", "Chiamate attive"),
        ("/acme/admin/cdr", "Registro chiamate"),
        ("/acme/admin/recordings", "Registrazioni"),
        ("/acme/admin/settings", "Impostazioni"),
    ]
    .into_iter()
    .map(|(href, label)| (href.to_string(), label))
    .collect();
    assert_eq!(flat, expected);
}

/// Etichette delle voci di tutti i gruppi, in ordine.
fn labels(nav: &[NavGroup]) -> Vec<&'static str> {
    nav.iter()
        .flat_map(|group| group.items.iter().map(|item| item.label))
        .collect()
}

/// Gruppi Panoramica / Telefonia / Sistema; un gruppo senza voci non c'è.
#[test]
fn tenant_entries_are_grouped() {
    let nav = tenant_nav_groups("acme", &admin());
    let groups: Vec<(&str, Vec<&str>)> = nav
        .iter()
        .map(|group| {
            (
                group.label,
                group.items.iter().map(|item| item.label).collect(),
            )
        })
        .collect();
    assert_eq!(
        groups,
        vec![
            (
                "Panoramica",
                vec![
                    "Dashboard",
                    "Chiamate attive",
                    "Registro chiamate",
                    "Registrazioni"
                ]
            ),
            (
                "Telefonia",
                vec![
                    "Interni",
                    "Telefoni",
                    "Rubrica",
                    "Code",
                    "Audio",
                    "IVR",
                    "Ring group",
                    "Parcheggio",
                    "Paging",
                    "Caselle vocali",
                    "Conferenze",
                    "Trunk",
                    "Rotte in uscita",
                    "Rotte in entrata",
                    "Orari",
                    "Classi di servizio"
                ]
            ),
            ("Sistema", vec!["Impostazioni"]),
            (
                "Automazioni",
                vec![
                    "Credenziali",
                    "Attuatori",
                    "Instradamenti dinamici",
                    "Script"
                ],
            ),
            (
                "Utenti e ruoli",
                vec!["Utenti", "Ruoli", "Token personali", "Applicazioni"]
            ),
            (
                "Personale",
                vec!["Il mio telefono", "I miei contatti", "I miei token"]
            ),
        ]
    );
    let only_queues = Permissions {
        queues: AccessLevel::Elenco,
        ..Permissions::default()
    };
    let nav = tenant_nav_groups("acme", &only_queues);
    assert_eq!(nav.len(), 2);
    assert_eq!(nav[0].label, "Telefonia");
    assert_eq!(nav[1].label, "Personale");
    // Ogni voce ha la sua icona.
    let icons: Vec<NavIcon> = tenant_nav_groups("acme", &admin())
        .iter()
        .flat_map(|group| group.items.iter().map(|item| item.icon))
        .collect();
    assert_eq!(
        icons,
        vec![
            NavIcon::Dashboard,
            NavIcon::ActiveCalls,
            NavIcon::CallLog,
            NavIcon::Recordings,
            NavIcon::Extensions,
            NavIcon::Phones,
            NavIcon::Contacts,
            NavIcon::Queues,
            NavIcon::Sounds,
            NavIcon::Ivr,
            NavIcon::RingGroups,
            NavIcon::Parking,
            NavIcon::Paging,
            NavIcon::Voicemail,
            NavIcon::Conferences,
            NavIcon::Trunks,
            NavIcon::OutboundRoutes,
            NavIcon::InboundRoutes,
            NavIcon::Schedules,
            NavIcon::Classes,
            NavIcon::Settings,
            NavIcon::Vault,
            NavIcon::Actuators,
            NavIcon::DynamicRoutes,
            NavIcon::Scripts,
            NavIcon::Users,
            NavIcon::Roles,
            NavIcon::PersonalTokens,
            NavIcon::Applications,
            NavIcon::MyPhone,
            NavIcon::PersonalContacts,
            NavIcon::MyTokens,
        ]
    );
}

#[test]
fn every_module_maps_to_its_entries() {
    for (permissions, expected) in [
        (
            Permissions {
                trunks: AccessLevel::Elenco,
                ..Permissions::default()
            },
            vec!["Trunk", "I miei contatti", "I miei token"],
        ),
        (
            Permissions {
                routes: AccessLevel::Lettura,
                ..Permissions::default()
            },
            vec![
                "Rotte in uscita",
                "Rotte in entrata",
                "Orari",
                "Classi di servizio",
                "I miei contatti",
                "I miei token",
            ],
        ),
        (
            Permissions {
                active_calls: AccessLevel::Elenco,
                ..Permissions::default()
            },
            vec!["Chiamate attive", "I miei contatti", "I miei token"],
        ),
        (
            Permissions::default(),
            vec!["I miei contatti", "I miei token"],
        ),
    ] {
        let nav = labels(&tenant_nav_groups("acme", &permissions));
        assert_eq!(nav, expected, "{permissions:?}");
    }
}

/// Etichette delle voci attive dopo `mark_active`.
fn active(nav: Vec<NavGroup>) -> Vec<&'static str> {
    nav.into_iter()
        .flat_map(|group| group.items)
        .filter(|item| item.active)
        .map(|item| item.label)
        .collect()
}

#[test]
fn current_entry_is_marked_active() {
    let nav = mark_active(
        tenant_nav_groups("acme", &admin()),
        "/acme/admin/extensions/new",
    );
    assert_eq!(active(nav), vec!["Interni"]);
    // La dashboard è attiva solo sul suo percorso, non su ogni pagina del
    // tenant.
    let nav = mark_active(tenant_nav_groups("acme", &admin()), "/acme/");
    assert_eq!(active(nav), vec!["Dashboard"]);
    // `/acme/admin/extensionsx` non è sotto `/acme/admin/extensions`.
    let nav = mark_active(
        tenant_nav_groups("acme", &admin()),
        "/acme/admin/extensionsx",
    );
    assert!(active(nav).is_empty());
}

#[tokio::test]
async fn mobile_sheet_marks_the_current_page() {
    let html = render("/acme/admin/trunks/new", Some(admin()));
    let sheet = &html[sheet_start(&html)..];
    let trunk = sheet.find(">Trunk<").unwrap();
    let tag = &sheet[sheet[..trunk].rfind("<a").unwrap()..trunk];
    assert!(tag.contains("aria-current=\"page\""), "{tag}");
    // Lo Sheet si apre dal suo trigger, visibile solo sotto `md`.
    assert!(html.contains("md:hidden"), "{html}");
}

#[tokio::test]
async fn platform_shell_has_the_platform_entries() {
    let expected = owned(&[
        ("/platform/", "Dashboard"),
        ("/platform/admin/tenants", "Tenant"),
        ("/platform/admin/trunks", "Trunk IP"),
        (
            "/platform/admin/script-approvals",
            "Approvazioni degli script",
        ),
        ("/platform/admin/calls", "Chiamate attive"),
        ("/platform/admin/security", "Sicurezza"),
        ("/platform/admin/backup", "Backup"),
        ("/platform/admin/provisioning", "Provisioning"),
        ("/platform/admin/firmware", "Firmware"),
        ("/platform/admin/sip-tls", "SIP cifrato"),
    ]);
    for url in [
        "/platform/",
        "/platform/admin/trunks",
        "/platform/admin/calls",
    ] {
        let html = render(url, None);
        assert_eq!(sidebar_links(&html), expected, "{url}: {html}");
        assert_eq!(mobile_links(&html), expected, "{url}: {html}");
        assert!(html.contains("action=\"/api/platform_logout\""), "{url}");
        assert!(!html.contains("/acme/"), "{url}");
    }
    let nav = platform_nav();
    assert_eq!(nav.len(), 1);
    assert_eq!(nav[0].label, "Piattaforma");
    assert_eq!(
        labels(&nav),
        vec![
            "Dashboard",
            "Tenant",
            "Trunk IP",
            "Approvazioni degli script",
            "Chiamate attive",
            "Sicurezza",
            "Backup",
            "Provisioning",
            "Firmware",
            "SIP cifrato"
        ]
    );
}

/// Senza permessi nel contesto (mai dopo la guardia) nessuna voce: chiuso
/// per difetto.
#[tokio::test]
async fn no_permissions_in_context_means_no_entries() {
    let html = render("/acme/admin/extensions", None);
    // Resta solo la voce «Personale»: non chiede alcun permesso.
    let only = owned(&[
        ("/acme/admin/me/contacts", "I miei contatti"),
        ("/acme/admin/me/tokens", "I miei token"),
    ]);
    assert_eq!(sidebar_links(&html), only, "{html}");
    assert_eq!(mobile_links(&html), only, "{html}");
}

/// Stub di `window.ScrollLock` nell'`<head>`, prima di qualunque script dei
/// componenti: un clic su un dialogo prima dell'idratazione non lancia
/// un'eccezione. `init()` di `use_scroll_lock` lo sostituisce (lo stub non
/// ha `isLocked` reale: è segnato con `__stub`).
#[tokio::test]
async fn head_defines_a_scroll_lock_stub() {
    let html = render("/acme/admin/extensions", Some(admin()));
    let head = &html[..html.find("</head>").unwrap()];
    assert!(head.contains("window.ScrollLock"), "{head}");
    assert!(head.contains("__stub"), "{head}");
    assert!(head.contains("lock:"), "{head}");
    assert!(head.contains("unlock:"), "{head}");
}

#[tokio::test]
async fn every_management_page_renders_its_title_in_the_shell() {
    for (url, title) in [
        ("/acme/admin/extensions", "Interni"),
        ("/acme/admin/extensions/new", "Nuovo interno"),
        ("/acme/admin/queues", "Code"),
        ("/acme/admin/sounds", "Audio"),
        ("/acme/admin/ivrs", "IVR"),
        ("/acme/admin/ring-groups", "Ring group"),
        ("/acme/admin/trunks", "Trunk"),
        ("/acme/admin/trunks/new", "Nuovo trunk"),
        ("/acme/admin/outbound-routes", "Rotte in uscita"),
        ("/acme/admin/inbound-routes", "Rotte in entrata"),
        ("/acme/admin/schedules", "Orari"),
        ("/acme/admin/classes", "Classi di servizio"),
        ("/acme/admin/calls", "Chiamate attive"),
        ("/acme/admin/cdr", "Registro chiamate"),
        ("/acme/admin/settings", "Impostazioni"),
        ("/platform/admin/trunks", "Trunk IP"),
        ("/platform/admin/calls", "Chiamate attive"),
    ] {
        let html = render(url, Some(admin()));
        assert!(html.contains(&format!(">{title}</h1>")), "{url}: {html}");
        assert_shell(url, &html);
    }
    // Pagine il cui titolo dipende dai dati ("Modifica interno 100" o, in
    // sola lettura, "Interno 100"): l'intestazione è dentro `Suspense`, che
    // il server rende completo in modalità `Async` (titoli provati in
    // `ui_manage_pages` del server e nei test dei componenti); qui, resa
    // sincrona, c'è il caricamento.
    for url in [
        "/acme/admin/extensions/100",
        "/acme/admin/queues/new",
        "/acme/admin/queues/500",
        "/acme/admin/trunks/sede",
        "/acme/admin/outbound-routes/new",
        "/acme/admin/outbound-routes/mobile",
        "/acme/admin/inbound-routes/new",
        "/acme/admin/inbound-routes/sede",
    ] {
        let html = render(url, Some(admin()));
        assert!(html.contains("Caricamento…"), "{url}: {html}");
        assert_shell(url, &html);
    }
}

/// Shell intorno alla pagina, senza risorse esterne.
fn assert_shell(url: &str, html: &str) {
    assert!(html.contains("data-name=\"Sidenav\""), "{url}");
    assert!(html.contains("data-name=\"CurrentUser\""), "{url}");
    assert!(!html.contains("Pagina non trovata"), "{url}");
    // Lo spazio dei nomi delle icone SVG non è una risorsa esterna.
    let html = html.replace("xmlns=\"http://www.w3.org/2000/svg\"", "");
    assert!(
        !html.contains("http://") && !html.contains("https://"),
        "risorsa esterna in {url}"
    );
}

/// `/platform/admin/...` non è letto come pagina di un tenant `platform`.
#[tokio::test]
async fn platform_pages_are_not_tenant_pages() {
    let html = render("/platform/admin/trunks", Some(admin()));
    assert!(!html.contains("tenant_logout"), "{html}");
    assert!(!html.contains("/platform/admin/extensions"), "{html}");
}

// --- Errori dei moduli ----------------------------------------------------

use yggdrasil_ui::server::{
    ACCESS_DENIED, HOST_HELD, IN_USE_BY_TRUNK, INVALID_PASSWORD, MANAGE_MESSAGES, REASON_TOO_LONG,
    SERVICE_UNAVAILABLE, error_message, is_manage_message,
};

#[test]
fn known_messages_and_fields_pass_unchanged() {
    let error = ManageError::at("password", INVALID_PASSWORD);
    assert_eq!(error.sanitized(), error);
    let error = ManageError::general(ACCESS_DENIED);
    assert_eq!(error.sanitized(), error);
    for message in MANAGE_MESSAGES {
        if !message.contains("{}") {
            assert!(is_manage_message(message), "{message}");
        }
    }
}

#[test]
fn parameters_are_only_identifiers_and_numbers() {
    let error = ManageError::with_params(None, IN_USE_BY_TRUNK, &["uscita_mobile", "entrata_sede"]);
    assert_eq!(
        error.message,
        "Il trunk è usato dalle rotte: uscita_mobile, entrata_sede"
    );
    assert_eq!(error.sanitized(), error);
    let error = ManageError::with_params(Some("reason"), REASON_TOO_LONG, &["500"]);
    assert_eq!(error.message, "Il motivo supera i 500 caratteri");
    assert_eq!(error.field.as_deref(), Some("reason"));
    let error = ManageError::with_params(None, HOST_HELD, &["acme/sede", "beta/uscita"]);
    assert_eq!(
        error.message,
        "L'host è già usato dai trunk: acme/sede, beta/uscita"
    );
    // Un parametro che non è un identificatore non entra mai nel messaggio.
    let error = ManageError::with_params(None, IN_USE_BY_TRUNK, &["chiama il 555 0100"]);
    assert_eq!(error, ManageError::general(SERVICE_UNAVAILABLE));
    let error = ManageError::with_params(None, IN_USE_BY_TRUNK, &[]);
    assert_eq!(error, ManageError::general(SERVICE_UNAVAILABLE));
    // Un modello sconosciuto nemmeno.
    let error = ManageError::with_params(None, "Testo libero {}", &["x"]);
    assert_eq!(error, ManageError::general(SERVICE_UNAVAILABLE));
}

/// Errori arrivati dal client o dall'URL (`__err`) di un form senza
/// JavaScript: testo, parametri o campo fuori elenco diventano il messaggio
/// generico, senza campo.
#[test]
fn forged_errors_become_the_generic_message() {
    for (field, message) in [
        (None, "Account sospeso: chiama subito il 555 0100"),
        (
            None,
            "Il trunk è usato dalle rotte: chiama subito il 555 0100",
        ),
        (None, "Il trunk è usato dalle rotte: "),
        (
            Some("password"),
            "password 'segreta1': non può contenere '='",
        ),
    ] {
        let forged = ManageError {
            field: field.map(str::to_string),
            message: message.to_string(),
            users: Vec::new(),
        };
        assert_eq!(
            forged.sanitized(),
            ManageError::general(SERVICE_UNAVAILABLE),
            "{message}"
        );
    }
    // Campo sconosciuto: il messaggio (noto) resta, il campo no.
    let forged = ManageError {
        field: Some("<script>".to_string()),
        message: INVALID_PASSWORD.to_string(),
        users: Vec::new(),
    };
    assert_eq!(forged.sanitized(), ManageError::general(INVALID_PASSWORD));
}

/// L'elenco chiuso è strutturale: qualunque `ManageError` viene codificato
/// verso il client (e decodificato dal client) già filtrato, anche se
/// costruito con un testo arbitrario.
#[test]
fn arbitrary_errors_are_filtered_when_encoded_and_decoded() {
    use leptos::server_fn::error::FromServerFnError;
    let leaked = ManageError::at("password", "password 'segreta1': non può contenere '='");
    let encoded = leaked.ser();
    assert!(
        !String::from_utf8_lossy(&encoded).contains("segreta1"),
        "{encoded:?}"
    );
    assert_eq!(
        ManageError::de(encoded),
        ManageError::general(SERVICE_UNAVAILABLE)
    );
    let unknown_field = ManageError::at("<script>", INVALID_PASSWORD);
    assert_eq!(
        ManageError::de(unknown_field.ser()),
        ManageError::general(INVALID_PASSWORD)
    );
    // Decodifica di un corpo forgiato (non passato da `ser`).
    let forged = leptos::server_fn::Bytes::from_static(
        br#"{"field":"password","message":"Account sospeso: chiama il 555 0100"}"#,
    );
    assert_eq!(
        ManageError::de(forged),
        ManageError::general(SERVICE_UNAVAILABLE)
    );
}

#[test]
fn manage_error_travels_as_a_server_function_error() {
    use leptos::server_fn::error::{FromServerFnError, ServerFnErrorErr};
    let error = ManageError::at("number", yggdrasil_ui::server::DUPLICATE_EXTENSION);
    let decoded = ManageError::de(error.ser());
    assert_eq!(decoded, error);
    // Gli errori di trasporto e quelli di altre server function diventano il
    // messaggio generico; i messaggi noti di sessione restano.
    assert_eq!(
        ManageError::from_server_fn_error(ServerFnErrorErr::Request("rete".into())),
        ManageError::general(SERVICE_UNAVAILABLE)
    );
    assert_eq!(
        ManageError::from_server_fn_error(ServerFnErrorErr::ServerError(ACCESS_DENIED.into())),
        ManageError::general(ACCESS_DENIED)
    );
    assert_eq!(
        ManageError::from(ServerFnError::ServerError("dettaglio interno".into())),
        ManageError::general(SERVICE_UNAVAILABLE)
    );
}

#[test]
fn error_message_accepts_management_messages() {
    let error = |message: &str| ServerFnError::ServerError(message.to_string());
    assert_eq!(error_message(&error(INVALID_PASSWORD)), INVALID_PASSWORD);
    assert_eq!(
        error_message(&error("Il trunk è usato dalle rotte: uscita")),
        "Il trunk è usato dalle rotte: uscita"
    );
    assert_eq!(
        error_message(&error("Il trunk è usato dalle rotte: 555 0100")),
        SERVICE_UNAVAILABLE
    );
}

/// Ogni modello ha al più un segnaposto: il controllo dei messaggi ricevuti
/// si basa su questo.
#[test]
fn templates_have_at_most_one_placeholder() {
    for message in MANAGE_MESSAGES {
        assert!(message.matches("{}").count() <= 1, "{message}");
    }
}

/// Una server function di gestione restituisce `ManageError` (codifica JSON
/// dell'errore, `FromServerFnError`): si compila e l'errore resta quello.
#[leptos::server(prefix = "/api", endpoint = "prova_errore_di_gestione")]
pub async fn prova_errore_di_gestione(campo: String) -> Result<(), ManageError> {
    Err(ManageError::at(&campo, INVALID_PASSWORD))
}

#[tokio::test]
async fn a_server_function_can_return_a_manage_error() {
    let error = prova_errore_di_gestione("password".to_string())
        .await
        .unwrap_err();
    assert_eq!(error, ManageError::at("password", INVALID_PASSWORD));
}

/// La shell carica Sonner (rust-ui) una volta, dal binario; il `Toaster`
/// si monta dopo l'idratazione (nell'HTML del server non c'è, così i toast
/// aggiunti da sonner.js non cambiano l'albero da idratare).
#[tokio::test]
async fn shell_loads_sonner_once_and_mounts_the_toaster_after_hydration() {
    for url in ["/acme/admin/extensions", "/platform/"] {
        let permissions = url.starts_with("/acme").then(admin);
        let html = render(url, permissions);
        assert!(!html.contains("data-name=\"SonnerList\""), "{url}: {html}");
        assert_eq!(
            html.matches("src=\"/app_components/lazy_load_sonner.js\"")
                .count(),
            1,
            "{url}: {html}"
        );
    }
}

/// Menu utente: la vista del percorso del registro chiamate (Predefinita
/// del tenant / Linea del tempo / Tabella), nella sidebar e nello Sheet,
/// solo per chi può leggere il registro.
#[tokio::test]
async fn user_menu_has_path_view_choice() {
    use yggdrasil_ui::layout::{PathViewItems, UserPathView};
    use yggdrasil_ui::server::PathViewChoice;

    let html = render("/acme/admin/extensions", Some(admin()));
    let start = sheet_start(&html);
    assert!(html[..start].contains("Vista del percorso"), "{html}");
    assert!(html[start..].contains("Vista del percorso"), "{html}");

    let no_cdr = Permissions {
        cdr: AccessLevel::Nessuno,
        ..admin()
    };
    let html = render("/acme/admin/extensions", Some(no_cdr));
    assert!(!html.contains("Vista del percorso"), "{html}");
    let html = render("/platform/", None);
    assert!(!html.contains("Vista del percorso"), "{html}");

    let html = yggdrasil_ui::render_ssr(|| {
        let choice = RwSignal::new(Some(UserPathView::Table));
        view! { <PathViewItems choice=choice tenant_default=PathViewChoice::Timeline /> }.to_html()
    });
    for text in ["Predefinita del tenant", "Linea del tempo", "Tabella"] {
        assert!(html.contains(text), "{text}: {html}");
    }
    assert!(
        html.contains("data-name=\"DropdownMenuRadioGroup\""),
        "{html}"
    );
    let items: Vec<&str> = html
        .split("data-name=\"DropdownMenuRadioItem\"")
        .skip(1)
        .collect();
    assert_eq!(items.len(), 3, "{html}");
    let checked: Vec<bool> = items
        .iter()
        .map(|item| item.contains("aria-checked=\"true\""))
        .collect();
    assert_eq!(checked, [false, false, true], "{html}");
}
